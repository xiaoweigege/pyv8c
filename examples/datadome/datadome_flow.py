"""在浏览器里走完 DataDome 的挑战，直到首页放行。

每一轮都是一次对首页的真实导航。首页被拦时，由页面自己的脚本完成挑战——
tags.js 的提交、interstitial 的设备检查、captcha 的滑块——放行后带着新的
Cookie 回到首页；仍然是 403 就进入下一轮，直到首页不再被 DataDome 拦下。

宿主不截取、不重放任何提交：页面的请求本来就经过 pyv8c 的网络层，带着同一份
Cookie 和同样的浏览器模拟。宿主只在传输层被动记录每次提交，用于日志和判断。
"""
import argparse
import asyncio
import functools
import random
import re
import sys
import time
from pathlib import Path
from urllib.parse import parse_qs, urljoin, urlsplit

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'pyv8c'))
sys.path.insert(0, str(ROOT))

from loguru import logger

from examples.datadome.neimanmarcus import drag_slider, frame_shows_blocked_page, slider_ready
from pyv8c import pyv8, register_transport
from pyv8c.async_api import Browser
from pyv8c.foundation import profile_path
from pyv8c.network.wreq import WreqTransport
from wreq import Emulation, Profile
from wreq.emulation import Platform

URL = 'https://www.canlii.org/'
# URL = 'https://www.neimanmarcus.com/'
# URL = 'https://www.cma-cgm.com/'
# URL = 'https://www.liberation.fr/'
# URL = 'https://www.hermes.com/us/en/product/sursoie-to-go-pouch-H087533CCAB/'
# URL = 'https://www.seloger.com/' # ip 封禁有
URL = 'https://www.ubaldi.com/accueil/'  # 有 captcha, 没通过 风控好像挺高的, 一旦环境没有通过,后面好像通过挺难的.
# URL = 'https://www.shutterstock.com/zh/?dd_referrer='
# URL = 'https://www.yelp.com/?dd_referrer='
# URL = 'https://www.hellyhansen.com/'
URL = 'https://www.norauto.fr/'  # redirect 之后会 403 可能需要继续处理？
# URL = 'https://www.fnac.com/'
# URL = 'https://free3d.com'
# URL = 'https://widget.thefork.com/en' # 有检测 tls 指纹, 开抓包会直接封禁

# DEFAULT_PROXY = 'http://127.0.0.1:9000'
DEFAULT_PROXY = 'http://127.0.0.1:7890'

#: 403 页面用 ``rt`` 说明这次走哪条路：``i`` 是 interstitial，``c`` 是 captcha。
_DD_PAGE = re.compile(r'\bvar\s+dd\s*=')
_CHALLENGE_ROUTE = re.compile(r'''['"]rt['"]\s*:\s*['"](\w+)['"]''')
#: 首页里的 tags.js 脚本：首页不拦，由页面自己加载并提交。
_TAGS_SCRIPT = re.compile(r'<script[^>]*\bsrc=["\']([^"\']*/tags\.js(?:\?[^"\']*)?)["\']', re.IGNORECASE)
_ROUTES = {'i': 'interstitial', 'c': 'captcha'}


def tags_submission(method, request_url, body):
    """这次请求是不是 tags.js 的提交。

    提交地址由站点决定，不去猜：页面可以用 ``ddoptions.endpoint`` 指定任意地址。
    能依赖的只有请求本身的形状——POST 到以 ``js`` 结尾的路径，表单里带着
    DataDome 的参数。
    """
    target = urlsplit(request_url)
    if method.upper() != 'POST' or not target.path.rstrip('/').endswith('/js'):
        return False
    if isinstance(body, bytes):
        body = body.decode('utf-8', 'replace')
    params = parse_qs(body or target.query, keep_blank_values=True)
    return all(params.get(name) for name in ('jsType', 'ddk'))


def submission_kind(method, request_url, body):
    """这次请求是哪一种挑战的提交：``interstitial``、``captcha``、``tags`` 或 ``None``。"""
    path = urlsplit(request_url).path.rstrip('/')
    if method.upper() == 'POST' and path.endswith('/interstitial'):
        return 'interstitial'
    if method.upper() == 'GET' and path.endswith('/captcha/check'):
        return 'captcha'
    return 'tags' if tags_submission(method, request_url, body) else None


def is_homepage(request_url, url):
    """是不是对首页的请求：同源、同路径，查询串可以不同（挑战通过后站点可能换一个查询串回来）。"""
    target, base = urlsplit(request_url), urlsplit(url)
    # 不带路径的地址（https://example.org）和根路径（https://example.org/）是同一个页面。
    return ((target.scheme, target.netloc, target.path or '/') == (base.scheme, base.netloc, base.path or '/'))


#: 放行脚本、样式、字体等资源的域：DataDome 自己的静态资源和 captcha 页自带的 Adobe Launch。
#: ``None``/``True`` 表示正常加载，``False`` 表示以空 200 拦截，与 ``resource_interceptor`` 一致。
_ALLOWED_HOSTS = (
    'captcha-delivery.com',
    'datadome.co',
    # 'adobedtm.com'
)


def allow_request(request_url, request, *, url, seen):
    """只放行 DataDome 自己的请求、tags.js 和首页；站点的其它依赖一律不加载。"""
    target = urlsplit(request_url)
    if target.scheme not in {'http', 'https'}:
        return None
    # 首页放行所有查询串：挑战通过后页面会带着来源等参数回到首页，如 /?dd_referrer=。
    if request.get('method', 'GET').upper() == 'GET' and is_homepage(request_url, url):
        return None
    host = target.hostname or ''

    if target.path.startswith('/common') or target.path.startswith('/captcha/assets'):
        return False

    # 先认 DataDome 自己的域：它的静态资源路径也可能以 /common 或 /captcha/assets 开头。
    if host.endswith(_ALLOWED_HOSTS):
        return None

    if submission_kind(request.get('method', 'GET'), request_url, request.get('body')):
        return None
    if seen['tags'] is not None:
        script, page = seen['tags']
        script = urljoin(page.geturl(), script)
        script_host = urlsplit(script).hostname
        # 脚本在站点自己的域名下时只放行脚本这一个地址，否则整个域的请求都会被放行。
        on_script_host = script_host != page.hostname and host == script_host
        if request_url == script or on_script_host:
            return None
    return False


def homepage_verdict(status, text):
    """首页这次响应是什么：``None`` 表示没被 DataDome 拦下。"""
    if status == 403 and _DD_PAGE.search(text):
        route = _CHALLENGE_ROUTE.search(text)
        return _ROUTES.get(route[1] if route else '', 'captcha')
    if status == 200 and _TAGS_SCRIPT.search(text):
        return 'tags'
    return None


class Transport(WreqTransport):
    """只观察，不改变任何请求：记下每次首页响应和每次挑战提交的结果。"""

    def __init__(self, *args, url, seen, **options):
        super().__init__(*args, **options)
        self._url = url
        self._seen = seen

    async def _single_call(self, request):
        response = await super()._single_call(request)
        try:
            await self._record(request, response)
        except Exception as error:  # noqa: BLE001 - 观察失败不该影响页面
            logger.warning('记录 {} 时出错：{}: {}', urlsplit(request.url).path,
                           type(error).__name__, error)
        return response

    async def _record(self, request, response):
        if request.method.upper() == 'GET' and is_homepage(request.url, self._url):
            text = response.text if response.status in (200, 403) else ''
            kind = homepage_verdict(response.status, text)
            if kind == 'tags':
                # 记下 tags.js 的地址：拦截资源时放行它。
                self._seen['tags'] = (_TAGS_SCRIPT.search(text)[1], urlsplit(request.url))
            # 这次请求发出之前是否已有 tags.js 的 Cookie：首页加载得慢时，tags.js 会在
            # 响应记录下来之前就提交，那不算带着 Cookie 的复访。
            # 这次请求之前 DataDome 是否拦下过首页：拦过之后首页再回到 200 就是放行。
            self._seen['home'].append({
                'status': response.status, 'kind': kind,
                'tags_before': len(_answers(self._seen, 'tags')),
                'blocked_before': any(item['kind'] in ('interstitial', 'captcha')
                                      for item in self._seen['home'])})
            return
        kind = submission_kind(request.method, request.url, getattr(request, 'body', None))
        if kind is None:
            return
        try:
            answer = response.json()
        except ValueError:
            answer = None
        if not isinstance(answer, dict):
            answer = {}
        self._seen['submissions'].append({
            'kind': kind, 'status': response.status, 'view': answer.get('view'),
            'cookie': answer.get('cookie'), 'url': request.url})


def _answers(seen, kind):
    return [item for item in seen['submissions'] if item['kind'] == kind]


async def _wait(predicate, timeout, message):
    deadline = time.monotonic() + timeout
    while not predicate():
        if time.monotonic() > deadline:
            raise RuntimeError(message)
        await asyncio.sleep(.1)


async def _accept_submission(seen, kind, before):
    """等这种挑战在 ``before`` 之后的一次提交有结果，并确认它拿到了 Cookie。

    返回这次提交的响应摘要；interstitial 的 ``view`` 是 ``captcha`` 时，它带的是
    进入验证码用的 Cookie，由调用方接着处理验证码。
    """
    await _wait(lambda: len(_answers(seen, kind)) > before, 30.0, f'{kind} 的提交在 30 秒内没有完成')
    answer = _answers(seen, kind)[-1]
    cookie = answer['cookie']
    if answer['status'] != 200 or not isinstance(cookie, str) or '=' not in cookie.split(';')[0]:
        raise RuntimeError(f'{kind} 的提交没有拿到 Cookie：HTTP {answer["status"]}，view={answer["view"]}')
    logger.info('{:<12} 提交：HTTP {}，view={}', kind, answer['status'], answer['view'])
    return answer


async def _return_home(page, url, seen, rounds, settle=6.0):
    """挑战通过后等页面自己回到首页；它不回去就由宿主导航一次。"""
    try:
        await _wait(lambda: len(seen['home']) > rounds, settle, '')
    except RuntimeError:
        logger.info('挑战通过后页面没有自己回到首页，由宿主再导航一次')
    if len(seen['home']) <= rounds:
        await page.goto(url, wait_until='domcontentloaded')


def _slider_pages(page):
    """带滑块的页面：captcha 的 iframe；顶层就是 captcha 页时是页面本身。"""
    pages = list(page._child_pages)
    if 'captcha-delivery' in str(page.url):
        pages.append(page)
    return pages


async def _answer_captcha(page, seen, before, timeout=30.0):
    """把滑块拖到底，直到 captcha 的 ``check`` 提交。"""
    started = checked = time.monotonic()
    # 滑块出现后先等 captcha 脚本挂好指针监听再拖：太早的拖动会被忽略，
    # 只能等 6 秒后重拖，把 check 推迟到 8 秒左右。控件就绪后再停 1.4~1.8 秒，
    # 让第一次拖动就落在真实用户的反应时间里。
    attempted = dragged = ready_at = None
    while len(_answers(seen, 'captcha')) <= before:
        now = time.monotonic()
        if now - started > timeout:
            raise RuntimeError(f'captcha 页面在 {int(timeout)} 秒内没有提交：滑块没有拖成，或页面没有滑块')
        # 封禁状态下的 captcha 页没有验证码可做：只有一段说明和一个联系支持的按钮。
        if now - checked > 1:
            checked = now
            if any(frame_shows_blocked_page(frame) for frame in _slider_pages(page)):
                raise RuntimeError('captcha 页面没有给出验证码，直接是封禁状态：'
                                   '出口 IP 或会话被 DataDome 拒绝，换出口后再试')
        frames = _slider_pages(page)
        if ready_at is None:
            if any(slider_ready(frame) for frame in frames):
                ready_at = now + random.uniform(1.4, 1.8)
            await page.sleep(.1)
            continue
        if now < ready_at:
            await page.sleep(.1)
            continue
        # 拖完迟迟没有提交就再拖一次：没拖成的滑块弹回原位，拖成的停在右端，
        # 行程不足 20 像素，drag_slider 自己会跳过它。
        if attempted is None or now - attempted > (6 if dragged else .5):
            attempted = now
            for frame in frames:
                if await drag_slider(frame):
                    dragged = True
                    break
        await page.sleep(.1)


async def run(*, url=URL, proxy=DEFAULT_PROXY, timeout=90, max_rounds=5):
    """访问 *url*，走完路上的每一道 DataDome 挑战，直到首页放行。"""
    started = time.monotonic()
    #: 首页的每次响应，以及每种挑战每次提交的结果。
    seen = {'home': [], 'submissions': [], 'tags': None}

    logger.info(f'访问: {URL}')

    def intercept(request_url, request):
        return allow_request(request_url, request, url=url, seen=seen)

    register_transport('datadome-flow', functools.partial(Transport, url=url, seen=seen), proxy=True)
    async with asyncio.timeout(timeout), Browser(
            environment=profile_path("darwin"),
            webgl_backend='angle',
            gpu_enabled=True,
            geoip=True,
            proxy=proxy, cache=False, resource_interceptor=intercept,
            http_engine='datadome-flow',
            http_options={
                'emulation': Emulation(
                    profile=Profile.Chrome154,
                    platform=Platform.MacOS,
                    http2=True,
                    headers=False,
                ),
                'timeout': 20,
                'tls_verify': False,
            },
    ) as browser:
        profile = await browser.new_profile_async()
        page = profile.new_page()
        await page.goto(url, wait_until='domcontentloaded', timeout=timeout)
        rounds = 0
        while True:
            rounds += 1
            if rounds > max_rounds:
                raise RuntimeError(f'连续 {max_rounds - 1} 轮挑战后首页仍被 DataDome 拦下')
            await _wait(lambda reached=rounds: len(seen['home']) >= reached, 20.0, '首页没有返回响应')
            home = seen['home'][rounds - 1]
            kind = home['kind']
            logger.info('第 {} 轮：首页 HTTP {}{}', rounds, home['status'],
                        f'，{kind} 挑战' if kind else '，未被 DataDome 拦下')
            if kind == 'tags' and (home['tags_before'] or home['blocked_before']):
                # 站点的正常页面就带着 tags.js。两种情况下 HTTP 200 的首页就是放行，不必再等
                # 它这一轮的提交：带着上一轮 tags.js 给的 Cookie 复访；或者 DataDome 之前拦下过
                # 首页、其它挑战通过后它又放行了。Cookie 不被接受时首页会是 403，那才进入下一轮。
                logger.info('首页 HTTP {}，不再处理这一轮的 tags.js', home['status'])
                break
            if kind is None:
                if home['status'] != 200:
                    # 429、5xx 等也不是 DataDome 的挑战页：重试只会得到同样的响应。
                    raise RuntimeError(f'首页是 HTTP {home["status"]}，但不是 DataDome 的拦截页：这是站点自己的拒绝')
                break
            # tags.js 可能在首页响应记录下来之前就提交了：那一笔也算这一轮的。
            answered = home['tags_before'] if kind == 'tags' else len(_answers(seen, kind))
            if kind == 'captcha':
                await _answer_captcha(page, seen, answered)
                await _accept_submission(seen, kind, answered)
            elif kind == 'interstitial':
                # interstitial 页面自己提交设备检查的结果。没通过时会转入验证码：
                # 页面随即加载验证码，把它拖过去才算完成这一轮。
                answer = await _accept_submission(seen, kind, answered)
                if answer['view'] == 'captcha':
                    logger.info('interstitial 未通过，转入 captcha')
                    answered = len(_answers(seen, 'captcha'))
                    await _answer_captcha(page, seen, answered)
                    await _accept_submission(seen, 'captcha', answered)
            else:
                # tags.js 页面自己提交；拿到 Cookie 后首页可能还有下一道挑战。
                await _accept_submission(seen, kind, answered)
            if kind == 'tags':
                await page.goto(url, wait_until='domcontentloaded')
            else:
                await _return_home(page, url, seen, rounds)
        return {'url': url, 'rounds': rounds, 'status': home['status'],
                'datadome': page.evaluate(
                    "(() => { const m = /(?:^|;\\s*)datadome=([^;]+)/.exec(document.cookie);"
                    " return m ? m[1] : ''; })()"),
                'submissions': seen['submissions'],
                'elapsed': round(time.monotonic() - started, 2)}


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--url', default=URL, help=f'目标站点，默认 {URL}')
    parser.add_argument('--proxy', default=DEFAULT_PROXY, help='代理地址；传 none 表示直连')
    parser.add_argument('--timeout', type=float, default=90, help='整体超时秒数')
    parser.add_argument('--max-rounds', type=int, default=5, help='最多经过几轮挑战')
    args = parser.parse_args()
    if args.timeout <= 0 or args.max_rounds < 1:
        parser.error('--timeout 必须为正数，--max-rounds 至少为 1')
    proxy = None if args.proxy.lower() in {'none', ''} else args.proxy
    logger.remove()
    logger.add(sys.stdout, level='INFO', filter=lambda record: record['name'] == __name__)
    for _ in range(1):
        try:
            result = await run(url=args.url, proxy=proxy, timeout=args.timeout, max_rounds=args.max_rounds)
            logger.success('首页放行：HTTP {}，共 {} 轮，耗时 {} 秒', result['status'], result['rounds'],
                           result['elapsed'])
        except TimeoutError:
            logger.error('运行失败：等待 {} 秒仍没有走完挑战', args.timeout)
            # return 1
        except (Exception, pyv8.JSException, pyv8.JavaScriptTerminated) as error:  # noqa: BLE001
            logger.error('运行失败：{}: {}', type(error).__name__, error)
            # return 1

    return 0


if __name__ == '__main__':
    raise SystemExit(asyncio.run(main()))
