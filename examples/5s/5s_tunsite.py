"""用 pyv8c 通用处理页面上的 Turnstile 挑战。

默认打开 NodeSeek 登录页：出现可点的 Turnstile 复选框才点击；从页面 DOM
的 cf-turnstile-response 隐藏输入读取当次 Token；随后通过 page.net 直接
提交固定无效测试凭据，确认服务端返回的是业务错误而不是验证失败。
"""
from __future__ import annotations

import argparse
import asyncio
import json
import math
import re
import ssl
import sys
from pathlib import Path
from urllib.parse import urljoin, urlsplit

from pyv8c.foundation import profile_path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'pyv8c'))

from loguru import logger
from pyv8c import pyv8
from pyv8c.async_api import Browser
from pyv8c.foundation.host_errors import HostStateError, RealmBusyError

URL = 'https://www.nodeseek.com/signIn.html'

# URL = 'https://getmeld.ai/contact'
# URL = 'https://www.yummyyum.co.uk/contact/'

DEFAULT_PROXY = 'http://127.0.0.1:7890'
DEFAULT_PROXY = 'http://127.0.0.1:9000'
CHECKBOX = 'input[type="checkbox"]'
RESPONSE_FIELD = 'input[name="cf-turnstile-response"]'
INVALID_USERNAME = 'pyv8c-invalid@example.com'
INVALID_PASSWORD = 'Invalid-CheckOnly-2026!'
CAPTCHA_ERROR_HINTS = (
    '验证码', '人机验证', '验证失败', '挑战失败',
    'captcha', 'turnstile', 'challenge', 'cloudflare', 'robot', 'verify',
)


def unverified_tls():
    """代理换证时让 wss 与 HTTP 的 verify=False 一样握上手。"""
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE
    return context


SITE_KEY_PATTERN = re.compile(r'''["'`](0x4[A-Za-z0-9_-]{20,})["'`]''')
KNOWN_SITE_KEYS = {
    'www.nodeseek.com': '0x4AAAAAAAaNy7leGjewpVyR',
    'getmeld.ai': '0x4AAAAAACzhqAvY9yWnxRlx',
}
_TURNSTILE_PAGE = '''<!doctype html><html><head><title>Turnstile</title></head><body>
<form id="login"><div id="turnstile"></div></form>
<script>
window.__turnstileReady = function() {
  turnstile.render('#turnstile', {sitekey: %s});
};
</script>
<script src="https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit&onload=__turnstileReady"></script>
</body></html>'''


def turnstile_page(site_key):
    return _TURNSTILE_PAGE % json.dumps(site_key)


def trim_resources(url, request):
    """只保留 Cloudflare Turnstile 挑战资源，站点脚本一律不加载。"""
    parsed = urlsplit(url)
    if parsed.scheme == 'blob':
        parsed = urlsplit(url[5:])
    host = parsed.hostname or ''
    path = parsed.path
    if (host == 'challenges.cloudflare.com'
            or host.endswith('.challenges.cloudflare.com')
            or path.startswith('/cdn-cgi/challenge-platform/')):
        return
    return False


async def find_site_key(page, url):
    home = await page.net.get(url, timeout=20)
    if home.status != 200:
        raise RuntimeError(f'页面 HTTP {home.status}')
    base = str(home.url or url)
    keys = set(SITE_KEY_PATTERN.findall(home.text))
    if not keys:
        host = urlsplit(base).hostname or ''
        known = KNOWN_SITE_KEYS.get(host)
        if known:
            keys.add(known)
        else:
            for src in re.findall(
                    r'''<script\b[^>]*\bsrc=["']([^"']+)["']''', home.text, re.I):
                script_url = urljoin(base, src)
                if urlsplit(script_url).hostname != host:
                    continue
                response = await page.net.get(script_url, timeout=20)
                if response.status == 200:
                    keys.update(SITE_KEY_PATTERN.findall(response.text))
                if keys:
                    # print('找到 keys')
                    break
    if len(keys) != 1:
        raise RuntimeError('无法从当前页面识别唯一的 Turnstile site key')
    return keys.pop(), base


def _is_turnstile_frame(owner):
    try:
        target = urlsplit(owner.document.url)
    except HostStateError:
        return False
    return (target.hostname == 'challenges.cloudflare.com'
            and '/turnstile/' in target.path)


def _login_probe_passed(record, expect=None):
    """登录接口正常返回业务错误（而非验证失败）才算 Token 被接受。"""
    if record['status'] >= 500:
        return False, f"HTTP {record['status']}"
    data = record['data']
    if not isinstance(data, dict):
        return False, f'非 JSON 响应：{record["text"][:120]}'
    message = str(data.get('message') or data.get('error') or '')
    lowered = message.lower()
    if message and any(hint in lowered for hint in CAPTCHA_ERROR_HINTS):
        return False, f'验证失败：{message}'
    if data.get('success') is not False:
        return False, f'意外的成功响应：{message or "success=true"}'
    if not message:
        return False, '响应缺少错误信息'
    if expect is not None and expect not in message:
        return False, f'响应消息不匹配：{message}'
    return True, message


async def run(*, url=URL, proxy=DEFAULT_PROXY, timeout=90,
              verify_login=True, expect=None):
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError('timeout 必须为有限正数')
    target = urlsplit(url)
    if target.scheme not in {'http', 'https'} or not target.hostname:
        raise ValueError('url 必须是完整的 http/https 地址')
    loop = asyncio.get_running_loop()
    started = loop.time()
    deadline = started + timeout
    logger.info('开始运行，目标 {}，等待预算 {:g}s', url, timeout)
    async with Browser(
            environment=profile_path('darwin'),
            geoip=True,
            cache=False, threaded_loaders=True, threaded_pages=True,
            proxy=proxy, gpu_enabled=True, webgl_backend='angle',
            resource_interceptor=trim_resources,
            http_engine='curl_cffi',
            http_options={'impersonate': 'chrome150', 'timeout': 20,
                          'retry': 5, 'verify': False},
            ws_options={'ssl': unverified_tls()},
    ) as browser:
        stage = '初始化 Profile（含 GeoIP）'
        scope = asyncio.timeout_at(deadline)
        try:
            async with scope:
                page = (await browser.new_profile_async()).new_page()
                stage = '识别 Turnstile sitekey'
                site_key, page_url = await find_site_key(page, url)
                logger.info('已识别 Turnstile sitekey: {}', site_key)
                stage = '加载 Turnstile 页面'
                await page.set_content(turnstile_page(site_key), url=page_url)
                logger.info('页面已加载，等待 Turnstile Token')
                clicked = set()
                token = None
                stage = '等待 Turnstile Token'

                def ready_checkbox():
                    from pyv8c.web.css.selectors import select
                    from pyv8c.web.dom.hit_testing import border_box

                    for owner, root in page._deep_roots():
                        if not _is_turnstile_frame(owner):
                            continue
                        for node in select(root, CHECKBOX):
                            if id(node) in clicked:
                                continue
                            try:
                                box = border_box(node)
                            except HostStateError:
                                continue
                            if box.width <= 0 or box.height <= 0:
                                continue
                            return node, owner
                    return None

                def read_token():
                    from pyv8c.web.css.selectors import select

                    for _owner, root in page._deep_roots():
                        for node in select(root, RESPONSE_FIELD):
                            try:
                                value = node.get_value()
                            except (AttributeError, HostStateError):
                                continue
                            if isinstance(value, str) and value.strip():
                                return value.strip()
                    return None

                while loop.time() < deadline:
                    if token is None:
                        try:
                            token = await page._call_async(read_token)
                        except (RealmBusyError, HostStateError):
                            token = None
                        if token is not None:
                            logger.info('已从 {} 取得 Token，长度 {} 耗时: {}',
                                        RESPONSE_FIELD, len(token), round(loop.time() - started, 2))
                            if not verify_login:
                                return {'token': token,
                                        'elapsed': round(loop.time() - started, 2)}

                    if token is None:
                        try:
                            found = await page._call_async(ready_checkbox)
                        except (RealmBusyError, HostStateError):
                            found = None
                        if found is not None:
                            node, owner = found
                            try:
                                await owner.mouse.click_element(node, delay=.08)
                            except (HostStateError, RealmBusyError):
                                pass
                            else:
                                clicked.add(id(node))
                                logger.info('已点击验证复选框，第 {} 次', len(clicked))

                    if token is not None and verify_login:
                        base = urlsplit(page_url)
                        origin = f'{base.scheme}://{base.netloc}'
                        stage = '等待登录接口响应'
                        logger.info('已取得 Token，通过 page.net 提交固定无效凭据')
                        response = await page.net.post(
                            f'{origin}/api/account/signIn',
                            json={'username': INVALID_USERNAME,
                                  'password': INVALID_PASSWORD},
                            headers={
                                'x-captcha-token': token,
                                'x-captcha-source': 'turnstile',
                                'Origin': origin,
                                'Referer': page_url,
                            },
                            timeout=20,
                        )
                        text = response.text
                        try:
                            data = response.json()
                        except (TypeError, ValueError):
                            data = None
                        record = {
                            'status': int(response.status),
                            'url': str(response.url),
                            'data': data,
                            'text': text[:500],
                        }
                        logger.info('登录请求 {} HTTP {}', record['url'], record['status'])
                        passed, detail = _login_probe_passed(record, expect)
                        if not passed:
                            raise RuntimeError(f'登录验收失败：{detail}')
                        return {'response': data, 'token': token,
                                'elapsed': round(loop.time() - started, 2)}

                    await page.sleep(min(0.25, max(0.0, deadline - loop.time())))
        except TimeoutError:
            if not scope.expired():
                raise
            raise TimeoutError(
                f'{timeout:g}s 等待预算已用完，当前阶段为{stage}') from None
    raise TimeoutError(f'{timeout:g}s 内未取得 Turnstile Token')


def main():
    parser = argparse.ArgumentParser(description='在 pyv8c 中处理 Turnstile 并验收。')
    parser.add_argument('--url', default=URL, help='包含 Turnstile 的目标页面')
    parser.add_argument('--proxy', default=DEFAULT_PROXY, help='代理地址；传 none 表示直连')
    parser.add_argument('--timeout', type=float, default=90, help='总等待预算秒数')
    parser.add_argument('--expect', default=None, help='登录接口预期的业务错误消息片段')
    parser.add_argument('--no-login', action='store_true', help='只取得 Token，不发送登录验收请求')
    args = parser.parse_args()
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error('--timeout 必须为有限正数')
    proxy = None if args.proxy.lower() in {'none', ''} else args.proxy

    logger.remove()
    logger.add(sys.stdout, level='INFO')
    try:
        result = asyncio.run(run(
            url=args.url, proxy=proxy, timeout=args.timeout,
            verify_login=not args.no_login, expect=args.expect,
        ))
    except (Exception, pyv8.JSException, pyv8.JavaScriptTerminated) as error:
        logger.error('运行失败：{}: {}', type(error).__name__, error)
        return 1
    if 'response' in result:
        message = result['response'].get('message', '') if isinstance(
            result['response'], dict) else ''
        logger.info('登录响应：{}（Token 长度 {}）',
                    message or '已验证', len(result['token']))
        logger.success('Turnstile 验收通过（耗时 {}s）', result['elapsed'])
    else:
        logger.success('Turnstile Token 已取得，长度 {}（耗时 {}s）',
                       len(result['token']), result['elapsed'])
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
