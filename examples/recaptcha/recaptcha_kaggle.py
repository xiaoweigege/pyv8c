"""用 pyv8c 加载 reCAPTCHA v2、导出渲染后的 HTML（含 iframe），并以无效测试凭据检查登录接口。"""
import argparse
import asyncio
import json
import os
import re
import sys
import tempfile
import threading
import time
from html import escape
from pathlib import Path
from urllib.parse import urljoin, urlsplit

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'pyv8c'))

from loguru import logger
from pyv8c.async_api import Browser
from pyv8c.network.curl_cffi import CurlCffiTransport

from pyv8c import pyv8, register_transport

# HOME = 'https://app.checkinpax.com/'
HOME = 'https://www.kaggle.com/account/login?phase=emailRegister&returnUrl=%2Fcompetitions%2FUBC-OCEAN'
# HOME = 'https://recaptcha-demo.appspot.com/recaptcha-v2-checkbox.php'

# LOGIN = 'https://api.checkinpax.com/api/login'
LOGIN = 'https://www.kaggle.com/api/i/users.AccountService/NewEmailRegistrationUser'
EXPECTED_MESSAGE = 'Invalid email or password.'
SITE_KEY = re.compile(r'''["'`](6L[A-Za-z0-9_-]{38})["'`]''')
SDK_HOSTS = {'www.google.com', 'www.gstatic.com', 'fonts.gstatic.com'}
DEFAULT_PROXY = 'http://127.0.0.1:7890'

SNAPSHOT = """(() => {
  const root = document.documentElement.cloneNode(true);
  root.querySelectorAll('script').forEach((node) => node.remove());
  root.querySelectorAll('base').forEach((node) => node.remove());
  let head = root.querySelector('head');
  if (!head) {
    head = document.createElement('head');
    root.insertBefore(head, root.firstChild);
  }
  const base = document.createElement('base');
  base.setAttribute('href', location.href);
  head.insertBefore(base, head.firstChild);
  return '<!DOCTYPE html>\\n' + root.outerHTML;
})()"""

GOOGLE_COOKIES_ENV = 'GOOGLE_COOKIES'
GOOGLE_STORAGE_ORIGIN = ('https', 'www.google.com', 443)
#: reCAPTCHA 在 www.google.com 下维护的 localStorage 项（不是 IndexedDB）。
GOOGLE_LOCAL_STORAGE = {
    'rc::a': 'MXVvaWprMDFsNGdnYzM=',
    'rc::f': '0aAI0srItfbBa3bfGXd-xP4_QskxHdYZ4vQb3n-95cTmhl-Rtn2uMqjPr1TieObIFhLtAcLKo',
}
#: 同一标签页内、同源的 anchor/bframe 共享这份 sessionStorage。
GOOGLE_SESSION_STORAGE = {
    'rc::c': 'BEIlNUXSklmhJ_NvLLos0dnt6-jB-aHDEW7JzrTCcSUtIro4aTtfQkjalJw58VPZRZGh8nU_6Z6gEokZqVK33XVTQo8sMtDx8SmfASXFDUbNBiWij',
}

WHISPER_MODEL = os.environ.get('WHISPER_MODEL', 'small')
AUDIO_DIR = Path(tempfile.gettempdir()) / 'pyv8c-recaptcha-audio'


def seed_google_cookies(jar, header):
    """把一段浏览器 ``Cookie`` 请求头注入 jar，作用域为 ``.google.com``。

    ``__Secure-*`` 和 ``__Host-*`` 必须带 ``secure`` 才会被存储；不写死具体
    cookie 名称，调用方传哪段就注入哪段。Google 的 ``__Secure-3P*`` 等是
    第三方 cookie，必须 ``SameSite=None`` 才会在跨站子资源请求里发送。
    """
    seeded = 0
    for item in header.split('; '):
        if '=' not in item:
            continue
        name, value = item.split('=', 1)
        if jar.set_from_document(
                'https://www.google.com/',
                f'{name}={value}; domain=google.com; path=/; secure; samesite=none',
        ):
            seeded += 1
    logger.info('已注入 {} 个 google.com cookie', seeded)
    return seeded


def seed_google_storage(profile, page):
    """给 https://www.google.com 预置 reCAPTCHA 的 localStorage / sessionStorage 项。"""
    area = profile._storage.local_storage_area(GOOGLE_STORAGE_ORIGIN)
    for key, value in GOOGLE_LOCAL_STORAGE.items():
        area.set(key, value)
    session = page.session_storage_area(GOOGLE_STORAGE_ORIGIN)
    for key, value in GOOGLE_SESSION_STORAGE.items():
        session.set(key, value)
    logger.info('已注入 google.com localStorage {} 项、sessionStorage {} 项',
                len(GOOGLE_LOCAL_STORAGE), len(GOOGLE_SESSION_STORAGE))


def trim_resources(url, request):
    target = urlsplit(url)
    if target.scheme in {'http', 'https'} and target.hostname not in SDK_HOSTS:
        return False


async def find_site_key(page):
    home = await page.net.get(HOME, timeout=20)
    if home.status != 200:
        raise RuntimeError(f'首页 HTTP {home.status}')
    keys = set(SITE_KEY.findall(home.text))
    if not keys:
        for src in re.findall(r'''<script\b[^>]*\bsrc=["']([^"']+)["']''', home.text, re.IGNORECASE):
            url = urljoin(HOME, src)
            if urlsplit(url).hostname == 'app.checkinpax.com' and '/assets/' in url:
                response = await page.net.get(url, timeout=20)
                if response.status != 200:
                    raise RuntimeError(f'应用脚本 HTTP {response.status}')
                keys.update(SITE_KEY.findall(response.text))
    if len(keys) != 1:
        raise RuntimeError('无法从当前应用中识别唯一的 site key')
    return keys.pop()


def iter_pages(page):
    """按 DOM 顺序返回页面及其 iframe 子页面。

    pyv8c 暂未公开 frame 集合 API；``_child_pages`` 是当前可用的内部入口，
    iframe 里的 reCAPTCHA anchor/bframe 只能从这里取到。
    """
    seen = set()

    def walk(current):
        if id(current) in seen or current.closed:
            return
        seen.add(id(current))
        yield current
        for child in getattr(current, '_child_pages', ()):
            yield from walk(child)

    yield from walk(page)


async def dump_rendered_html(page, directory):
    """把当前页面和所有 iframe 子页面的渲染后 HTML 写入 directory。

    顶层页面写成 ``index.html``，子页面依次写成 ``frame-1.html`` 等，
    ``manifest.json`` 记录每个文件对应的 URL。
    """
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    entries = []
    for index, current in enumerate(iter_pages(page)):
        name = 'index.html' if index == 0 else f'frame-{index}.html'
        markup = await current.evaluate_async(SNAPSHOT, timeout=30)
        (directory / name).write_text(markup, encoding='utf-8')
        entries.append({'file': name, 'url': current.url, 'length': len(markup)})
    (directory / 'manifest.json').write_text(
        json.dumps(entries, ensure_ascii=False, indent=2), encoding='utf-8')
    return entries


async def click_checkbox(page):
    """在 reCAPTCHA anchor 子页面里点击复选框，并返回点击后的状态 class。"""
    anchor = next((current for current in iter_pages(page)
                   if '/recaptcha/api2/anchor' in current.url), None)
    if anchor is None:
        raise RuntimeError('未找到 reCAPTCHA anchor frame')
    center = anchor.evaluate("""(() => {
      const box = document.querySelector('#recaptcha-anchor');
      if (!box) return null;
      const rect = box.getBoundingClientRect();
      return [rect.x + rect.width / 2, rect.y + rect.height / 2];
    })()""")
    if center is None:
        raise RuntimeError('未找到 reCAPTCHA 复选框')
    logger.info('点击 reCAPTCHA 复选框：({:.1f}, {:.1f})', *center)
    await anchor.mouse.click(*center, delay=.06)
    state = ''
    for _ in range(20):
        state = anchor.evaluate(
            "(document.querySelector('#recaptcha-anchor') || {}).className || ''")
        if 'loading' in state or 'checked' in state:
            break
        await page.sleep(.1)
    return state


async def wait_for_challenge(page, timeout=8):
    """等 bframe 把图片挑战渲染出来；token 已返回或超时则停止等待。"""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if page.evaluate('globalThis.result && result.token !== null'):
            return False
        for current in iter_pages(page):
            if '/recaptcha/api2/bframe' in current.url and current.evaluate(
                    "!!document.querySelector('#rc-imageselect, .rc-imageselect')"):
                return True
        await page.sleep(.2)
    return False


_WHISPER_MODELS = {}
_WHISPER_LOCK = threading.Lock()
_WORD_DIGITS = {word: str(index) for index, word in enumerate(
    ('zero', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine'))}
_WORD_DIGITS['oh'] = '0'


def _get_whisper_model(model_name=WHISPER_MODEL):
    """按需创建并缓存模型；启动预加载与首次转写共用同一份。"""
    try:
        from faster_whisper import WhisperModel
    except ImportError as error:
        raise RuntimeError('缺少 faster-whisper，请先执行 pip install faster-whisper') from error
    with _WHISPER_LOCK:
        model = _WHISPER_MODELS.get(model_name)
        if model is None:
            try:
                model = WhisperModel(model_name, device='mps', compute_type='int8_float16')
                logger.info('faster-whisper {} 使用 MPS（int8_float16）', model_name)
            except (RuntimeError, ValueError) as error:
                logger.warning('MPS 不可用（{}: {}），回退 CPU', type(error).__name__, error)
                model = WhisperModel(model_name, device='cpu', compute_type='int8')
            _WHISPER_MODELS[model_name] = model
        return model


def _warmup_whisper(model):
    """跑一段静音，把 MPS 首次调用的 Metal 内核编译提前到预加载阶段。"""
    import numpy as np
    list(model.transcribe(np.zeros(16000, dtype=np.float32), language='en',
                          beam_size=1)[0])


async def preload_whisper(model_name):
    started = time.monotonic()
    model = await asyncio.to_thread(_get_whisper_model, model_name)
    await asyncio.to_thread(_warmup_whisper, model)
    logger.info('faster-whisper {} 预加载完成（{}s）', model_name,
                round(time.monotonic() - started, 2))
    return model


def transcribe_audio(path, model_name=WHISPER_MODEL):
    """用本地 faster-whisper 把音频转成文本；首次调用会下载模型。"""
    model = _get_whisper_model(model_name)
    segments, _info = model.transcribe(str(path), language='en', beam_size=5,
                                       vad_filter=False, condition_on_previous_text=False)
    return ' '.join(segment.text.strip() for segment in segments)


def answer_from_text(text):
    """整句语音题提交原文；遇到数字题（转写基本全是数字词）拼成数字串。"""
    tokens = re.findall(r"[a-z0-9']+", text.lower())
    digits = ''.join(
        token if token.isdigit() else _WORD_DIGITS.get(token, '')
        for token in tokens
    )
    digitish = sum(1 for token in tokens if token.isdigit() or token in _WORD_DIGITS)
    if len(digits) >= 3 and digitish >= len(tokens) * 0.5:
        return digits
    return ' '.join(tokens)


def challenge_frame(page):
    return next((current for current in iter_pages(page)
                 if '/recaptcha/api2/bframe' in current.url and not current.closed), None)


def audio_source(frame):
    return frame.evaluate("""(() => {
      const audio = document.querySelector('#audio-source');
      return audio ? (audio.src || audio.href || '') : '';
    })()""")


def audio_error(frame):
    return frame.evaluate("""(() => {
      const message = document.querySelector('.rc-audiochallenge-error-message');
      if (!message) return '';
      const style = getComputedStyle(message);
      return style.display === 'none' || style.visibility === 'hidden'
        ? '' : message.textContent.trim();
    })()""")


def live_frame(page, fallback):
    """bframe 可能被导航替换，每次都用当前页面里的那个。"""
    return challenge_frame(page) or fallback


async def switch_to_audio(page, frame, timeout=20):
    """切到音频挑战；pyv8c 的布局里音频按钮与 verify 按钮重叠，鼠标点会点错。"""
    frame = live_frame(page, frame)
    frame.evaluate("document.querySelector('#recaptcha-audio-button')?.click()")
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        frame = live_frame(page, frame)
        src = audio_source(frame)
        if src:
            return src
        await page.sleep(.2)
    raise RuntimeError('音频挑战未加载')


async def wait_new_audio(page, frame, previous, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        frame = live_frame(page, frame)
        src = audio_source(frame)
        if src and src != previous:
            return src
        await page.sleep(.2)
    return ''


async def wait_audio_outcome(page, frame, previous_src, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if page.evaluate('!!(globalThis.result && result.token !== null)'):
            return 'token'
        frame = live_frame(page, frame)
        if not frame.closed:
            src = audio_source(frame)
            if src and src != previous_src:
                return 'retry'
            message = audio_error(frame)
            if message:
                logger.warning('音频挑战提示：{}', message)
                return 'retry'
        await page.sleep(.3)
    return 'timeout'


def submit_audio_answer(frame, answer):
    payload = json.dumps(answer)
    return frame.evaluate(f"""(() => {{
      const input = document.querySelector('#audio-response');
      const verify = document.querySelector('#recaptcha-verify-button');
      if (!input || !verify) return false;
      input.value = {payload};
      input.dispatchEvent(new Event('input', {{bubbles: true}}));
      input.dispatchEvent(new Event('change', {{bubbles: true}}));
      verify.click();
      return true;
    }})()""")


async def solve_audio_challenge(page, *, timeout=120, attempts=5, audio_dir=AUDIO_DIR,
                                model_name=WHISPER_MODEL, model_task=None):
    """切到音频挑战，下载音频、转写、回填并提交；失败自动换题重试。"""
    deadline = time.monotonic() + timeout
    if model_task is not None:
        await model_task
    frame = challenge_frame(page)
    if frame is None:
        raise RuntimeError('未找到 reCAPTCHA bframe')
    src = audio_source(frame) or await switch_to_audio(page, frame)
    audio_dir = Path(audio_dir)
    audio_dir.mkdir(parents=True, exist_ok=True)
    for attempt in range(1, attempts + 1):
        if time.monotonic() > deadline:
            raise TimeoutError('音频挑战超时')
        frame = live_frame(page, frame)
        if not src:
            src = await switch_to_audio(page, frame)
        logger.info('音频地址：{}', src)
        download_started = time.monotonic()
        response = await frame.net.get(src, timeout=20)
        body = response.body if isinstance(response.body, (bytes, bytearray)) \
            else (response.body or '').encode()
        path = audio_dir / f'attempt-{attempt}.mp3'
        path.write_bytes(body)
        download_elapsed = time.monotonic() - download_started
        transcribe_started = time.monotonic()
        text = await asyncio.to_thread(transcribe_audio, path, model_name)
        transcribe_elapsed = time.monotonic() - transcribe_started
        answer = answer_from_text(text)
        logger.info('音频挑战 #{}（{} 字节，下载 {:.2f}s，识别 {:.2f}s）转写：{!r}',
                    attempt, len(body), download_elapsed, transcribe_elapsed, text)
        logger.info('提交答案：{!r}', answer)
        if not answer:
            raise RuntimeError('语音识别结果为空')
        if not submit_audio_answer(live_frame(page, frame), answer):
            raise RuntimeError('未找到音频输入框或提交按钮')
        outcome = await wait_audio_outcome(
            page, frame, src, timeout=max(1, min(30, deadline - time.monotonic())))
        if outcome == 'token':
            logger.info('音频挑战已通过')
            return answer
        if outcome != 'retry':
            raise TimeoutError('音频挑战提交后无响应')
        src = await wait_new_audio(page, frame, src)
        if not src:
            previous = audio_source(live_frame(page, frame))
            live_frame(page, frame).evaluate(
                "document.querySelector('#recaptcha-audio-button')?.click()")
            src = await wait_new_audio(page, frame, previous)
        if not src:
            raise RuntimeError('音频挑战失败后没有新题目')
    raise RuntimeError(f'音频挑战重试 {attempts} 次仍未通过')


async def run(*, proxy=DEFAULT_PROXY, timeout=90, dump_html=None, google_cookies=None,
              solve_audio=True, whisper_model=WHISPER_MODEL):
    started = time.monotonic()
    # 模型加载与页面初始化并行，挑战出现时通常已就绪。
    whisper_task = (asyncio.create_task(preload_whisper(whisper_model))
                    if solve_audio else None)
    if whisper_task is not None:
        # 未出现挑战时会取消任务；先取走异常，避免 asyncio 报未处理告警。
        whisper_task.add_done_callback(
            lambda task: None if task.cancelled() else task.exception())

    register_transport('recaptcha-demo', CurlCffiTransport, proxy=True)
    logger.info('加载当前应用与 reCAPTCHA SDK（代理：{}）', proxy or '直连')
    from pyv8c.foundation import profile_path
    async with asyncio.timeout(timeout), Browser(
            environment=profile_path("darwin"),
            geoip=True,
            proxy=proxy, cache=False, resource_interceptor=trim_resources,
            http_engine='recaptcha-demo', http_options={'impersonate': 'chrome150', 'timeout': 20, 'verify': False},
    ) as browser:
        profile = await browser.new_profile_async()
        if google_cookies:
            seed_google_cookies(profile.cookies, google_cookies)
        page = profile.new_page()
        # seed_google_storage(profile, page)
        # key = await find_site_key(page)
        key = '6LenZ0EUAAAAADh8FOnx3APzeEQxffiRaD9rcYs1'
        logger.info('reCAPTCHA sitekey: {}', key)
        await page.set_content(f'''<!doctype html>
          <script src="https://www.google.com/recaptcha/api.js?hl=en"></script>
          <form id="login"><button id="submit" type="button">Log in</button></form>
          <div id="recaptcha" class="g-recaptcha" data-sitekey="{escape(key, quote=True)}"
               data-callback="onCaptcha" data-expired-callback="onCaptchaExpired"></div>
          <script>globalThis.result = {{token: null, error: null}};
          globalThis.onCaptcha = token => {{
            globalThis.result = {{token: token, error: null}};
          }};
          globalThis.onCaptchaExpired = () => {{
            globalThis.result = {{token: null, error: 'expired'}};
          }};
          </script>
          ''', url=HOME, timeout=30)

        # v2 widget 必须按页面方式加载；?render=<key> 只适用于 invisible/v3。
        await page.wait_for(
            "typeof grecaptcha === 'object' && typeof grecaptcha.getResponse === 'function'",
            timeout=timeout,
        )
        await page.wait_for_selector('#recaptcha iframe', timeout=timeout)
        logger.info('reCAPTCHA v2 widget 已就绪')

        if dump_html:
            entries = await dump_rendered_html(page, dump_html)
            logger.info('已导出渲染后的 HTML（{} 个 frame）：{}', len(entries), dump_html)

        await page.sleep(1)  # 等 widget 把 challenge frame 挂好。
        state = await click_checkbox(page)
        logger.info('reCAPTCHA 复选框点击后状态：{}', state)

        challenged = await wait_for_challenge(page)
        if dump_html:
            after = Path(dump_html) / 'after-click'
            entries = await dump_rendered_html(page, after)
            logger.info('已导出点击后的 HTML（{} 个 frame）：{}', len(entries), after)

        if challenged:
            logger.info('检测到 reCAPTCHA 图片挑战')
            if not solve_audio:
                raise RuntimeError('检测到 reCAPTCHA 图片挑战')
            audio_dir = (Path(dump_html) / 'audio') if dump_html else AUDIO_DIR
            await solve_audio_challenge(page, timeout=timeout, audio_dir=audio_dir,
                                        model_name=whisper_model, model_task=whisper_task)
        elif whisper_task is not None:
            whisper_task.cancel()

        await page.wait_for('result.token !== null || result.error !== null', timeout=timeout)
        result = json.loads(page.evaluate('JSON.stringify(result)'))
        token = result['token']
        if not isinstance(token, str) or not token:
            raise RuntimeError(result['error'] or 'reCAPTCHA 未返回 Token（可能停在挑战页）')
        logger.info('reCaptchaToken: {}', token)
        data = {
            "captchaResponse": token,
            "displayName": 'fsdfdsfsd',
            "email": '4324234234@gmail.com',
            "iWishToSubscribeToYourNewsletter": True,
            "password": 'fsdfdsfsd',
            "returnUrl": "/competitions/UBC-OCEAN",
            "userName": 'fsdfdsfsd',
            "newsEmailSignupWasOptOut": True
        }
        response = await page.net.post(LOGIN, json=data, headers={'Origin': HOME.rstrip('/'), 'Referer': HOME},
                                       timeout=20)
        body = response.json()
        logger.info(response.text)

        if 'CAPTCHA_MISSING' in response.text:
            raise RuntimeError(f'验收失败：HTTP {response.status}, {response.text[:200]}')
        return {'response': body, 'token': token, 'elapsed': round(time.monotonic() - started, 2)}


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--proxy', default=DEFAULT_PROXY, help='代理地址；传 none 表示直连')
    parser.add_argument('--timeout', type=float, default=90)
    parser.add_argument('--dump-html', metavar='DIR', help='导出渲染后的 HTML（含 iframe）到指定目录', default='./html')
    parser.add_argument('--google-cookies',
                        default='__Secure-3PSID=g.a000FwneRQyw5Dp7hyk6WQJDgTTYGVQiVZjwTsh4jNrD7kbjTHsPqgeROs-bDI5ovyWkTG6KrQACgYKASASARYSFQHGX2MiNgzFnqx28Y4cvJSY_jX52RoVAUF8yKp4_PmxVYPKqLOa7rQTVFuq0076; __Secure-3PAPISID=D52c-dmjAK0gwe_x/AQCK0xq_CCAgwfm4e; __Secure-3PSIDTS=sidts-CjEBnJZzalKueuWPNBd5s_NGIiO4_KltGSzMkOj2j8KPiAgKFg-TCIsveBNFUVB_e-vMEAA; NID=CrEDCAES4wIBktb8T1xNhMT6aXIqnSZcmAZJCap8IpzA0AjQENCdPs5zZuD78Bg51EPjo-b_iypPPNLeG0QrVazvokPmqjNXHDS3yhSnAbgv1ThzwKokmU86b72CsddReTFQ9elcQB2mcZXeWHGcAti_sBrRETS4_bZWshqKWSM-ORctzTOqzvL4phEFJXxlXNS0SgAZG35qbWEoPE3W9ejx-zDr3gJhx36YS5XVy0egQEMtql6Na4RPduYdcKIjKuJqTE-ONYIZaNP_Ayw51KGNSYtq6JiBwUwCtkzkMDSH7pfYJJRXDXynAvwy6UgZwYDjdFkEm6ZpB2-A9CKftBFIdKLiyGkcUKoaqfS6uNlydHARG2ylDQ4bmTHsLz0CYv6y5-Aug4umzmeXmybVIFVr_0qZVcXiAy081uxolLSEh7wb_gPXIDc4-n-snrcRM6WRxc-6Slnk_9UOKETo2Br2BMYXNwPHmj2WKAEyRQFG1o4fGIxd7RpWQkHYaDTX1zVgRZwJtRFSdQOCcaLNEoTAi53NyJQ65zPaF5u9UoR16zXkLc5CIJBqBxNbuMC-HdreAw; __Secure-3PSIDCC=APD_SKGm2Vs1V7P-z59FaRaZTkYHDw_0brGy-j0KL9dlH9pE4ozQJkLyUjhcezUDmlLuwH2k_g',

                        help=f'Google 账号 Cookie 请求头；省略时读 ${GOOGLE_COOKIES_ENV} 环境变量')
    parser.add_argument('--no-audio', action='store_true',
                        help='出现图片挑战时不切换到音频')
    parser.add_argument('--whisper-model', default=WHISPER_MODEL,
                        help=f'faster-whisper 模型名（默认 {WHISPER_MODEL}）')
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error('--timeout 必须为正数')
    proxy = None if args.proxy.lower() in {'none', ''} else args.proxy
    cookie_header = args.google_cookies
    cookie_header = None
    # cookie_header = 'OTZ=8907082_24_24__24_; SID=g.a000Fgkw958I8El5JpZLOywLfTp_TyMnD14Mi1jdGI8e9-vtZr6FedIjCi6BaHkuwmf3_SG3ogACgYKAdMSARASFQHGX2Mi5ot9y6z-HBCWJe68RlRN3hoVAUF8yKr1kKLroxAxYTqilfeuF9SX0076; __Secure-1PSID=g.a000Fgkw958I8El5JpZLOywLfTp_TyMnD14Mi1jdGI8e9-vtZr6FcmsfvsK1iAi9-xd3Af43hAACgYKAcASARASFQHGX2MipNHgiFVSZfC0plPvA3SmUBoVAUF8yKotf_A73KbV467TSfvcMSwx0076; __Secure-3PSID=g.a000Fgkw958I8El5JpZLOywLfTp_TyMnD14Mi1jdGI8e9-vtZr6F5fPBh28C0HVz7nAafy8RkwACgYKAc4SARASFQHGX2MivXUxz2OQAnNZzC2S_P1HWRoVAUF8yKqt-MV3meWKDIIgdR2FmN5z0076; HSID=A2PODOkAlWpz1meav; SSID=AqYm3ltN1sa04Jc04; APISID=sJkdLpukE8t-Nlm5/AEZvDW2_B1oyQzWyE; SAPISID=f1_ThEBD28ZEW05G/A8ntgNUjftDIMPn2E; __Secure-1PAPISID=f1_ThEBD28ZEW05G/A8ntgNUjftDIMPn2E; __Secure-3PAPISID=f1_ThEBD28ZEW05G/A8ntgNUjftDIMPn2E; __Host-GAPS=1:qjsaGjmtCGhXqAkIcVCFWcK07KbMuXkG6xzaM0dihF-QtdqILI3y7ezALuni9A5RfY-hvxgSkmXy2CK0fxDZNeHBaN5bgw:OugJBWIzA3xZgj49; ACCOUNT_CHOOSER=AFx_qI78I1tWt48BbB06WduRt5HGz7wOHBxjxEAlNJ3m4dbt7HYGg6u5A3XrLY_s6WSvHNAjnBEeumcf28xIlUvZIg7OvV3xnuanM_aIOrvnxDjs_wo02Nv0T32vfuKr_839DORraRqaKptQTiOfu58eb4XXbCyXmw; LSID=o.myaccount.google.com:g.a000Fgkw9z2GPgnaHJvd16sw6Xn4aRcla7HiNU2v2c9jTqx35wRdARfFKQUqdDPru2DhwCGQAwACgYKAe4SARASFQHGX2MiKxfFTd97Jbn4SBC7XdsT-xoVAUF8yKpdW4VjbyEgqkat6aTwKwA_0076; __Host-1PLSID=o.myaccount.google.com:g.a000Fgkw9z2GPgnaHJvd16sw6Xn4aRcla7HiNU2v2c9jTqx35wRdITi7wBaGW98YKgLYWHCuEgACgYKAegSARASFQHGX2MisSej49KlHauBf2WYMq7IyBoVAUF8yKpuO0pgpZFgzK4SEq3eY7DG0076; __Host-3PLSID=o.myaccount.google.com:g.a000Fgkw9z2GPgnaHJvd16sw6Xn4aRcla7HiNU2v2c9jTqx35wRdQivSUdjl1i85gF0V7ZgUJQACgYKAWESARASFQHGX2Mi-L9mHaCokxf_eMr13FTjERoVAUF8yKoMWm7bVo4tttPjqsui_r6x0076; OSID=g.a000Fgkw93BFyPvCRvVJC-0B250SpIR_ecOF4qooEFscW2rYxL-iumv_9-RPZlZYJMByD4DVhQACgYKAUUSARASFQHGX2MiCBltA0kd5lelXRDzSwkaixoVAUF8yKqwMnqFk8eKhgbNNVWriEdP0076; __Secure-OSID=g.a000Fgkw93BFyPvCRvVJC-0B250SpIR_ecOF4qooEFscW2rYxL-iIlqbp9fox8mOeDi6j_pMzQACgYKAVYSARASFQHGX2MioscvO-NO43dPV4s4rhkQcBoVAUF8yKqsgd4QYOqUnjfrt3YGaOEw0076; SEARCH_SAMESITE=CgQIu6IB; AEC=Aaa9EJoilN65JwKaiZIgnHnR9U0HBANQ6HBuzfLiEbHxjt5ZWMs0m6kEuq8; __Secure-1PSIDTS=sidts-CjEBnJZzau-lxyb3VlXF_tSQZL1kaUmJxAY4jna0ih4XOFMSz5y1dT4xRBYU5BYq6IkmEAA; __Secure-3PSIDTS=sidts-CjEBnJZzau-lxyb3VlXF_tSQZL1kaUmJxAY4jna0ih4XOFMSz5y1dT4xRBYU5BYq6IkmEAA; NID=CvwCCAESrgIBktb8T5sDSnf5dyfS1jG1n4ABxBgse31mSOMyrMZOWi31Y3MjeshPXZtGBm4yFWliJ0yQgDEQfTYAG2waK0hocewW478hOl033NqN8I5WNlvutyQZx7iFlIfIwPqV_DjpxJuYWAyWMMYuHSuvr1gAuf6GWgFr4KudNkXg1FNQz31Qa-hnDMMzVonXH25vwxqb5rTRyxrvtmFVN8Urxie1X2BmfoQkeyhVI4sohL57IBXInCFqOLW4RaZs61yQG9jstZq-dOJi80EVQAVoqGZPpVbOGFaEn887CBlIY54uWnQlMTNwzQ6QbP5i754qh9pAy-PGzIaw1PSJkpT3bFDJr9hvjdMsMYGE3DKRzx-2Cwtnwld6UKKYYpP9QBLzSHf3emygJqASu25xnuxy-ygBMkUBRtaOH_tlcFuFVYHzIF0UuzUSCwWyasZLduwCWmKhlFDotnTYK8B-PQL2FLV-LwkmB92cWRT85DI3_7vb7ylbgZHHtA0; SIDCC=APD_SKF6BQqnZ_fp0OI9m7m4-mW8aZKpYadztLchAsPF70tLzdXFEUSJPh6MgwL-2KaKw-NB; __Secure-1PSIDCC=APD_SKGVbCDFfUFmYE9VQLa21UevMhRVfRMDsmSYHcUKGvX-DoIYN1Wb4Wc_UsREPnwEirdX_w; __Secure-3PSIDCC=APD_SKFzKlGtOtwC8UgTpUX1e94Rruslg7z0-NyT3wRKbCsqPw1AvJBvBtT44V2UXE_QMcgrAg'

    if cookie_header is None:
        cookie_header = os.environ.get(GOOGLE_COOKIES_ENV)
    logger.remove()
    logger.add(sys.stdout, level='INFO')
    try:
        result = await run(
            proxy=proxy, timeout=args.timeout, dump_html=args.dump_html,
            google_cookies=cookie_header,
            solve_audio=not args.no_audio, whisper_model=args.whisper_model,
        )
    except (TimeoutError, RuntimeError,
            pyv8.JSException, pyv8.JavaScriptTerminated) as error:
        logger.error('验收失败：{}: {}', type(error).__name__, error)
        return 1
    logger.info('登录响应：{}', json.dumps(result['response'], ensure_ascii=False))
    logger.success('验证通过，Token 长度 {}（耗时 {}s）', len(result['token']), result['elapsed'])
    return 0


if __name__ == '__main__':
    raise SystemExit(asyncio.run(main()))
