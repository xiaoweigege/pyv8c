"""The NodeSeek Turnstile example accepts business errors with a valid token."""
import importlib.util
import json
from pathlib import Path

import pytest

pytest.importorskip('pyv8c.pyv8')


@pytest.fixture(scope='module')
def example():
    path = Path(__file__).resolve().parents[3] / 'examples/5s/5s_tunsite.py'
    spec = importlib.util.spec_from_file_location('tunsite_case_test', path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def record(status, body):
    text = body if isinstance(body, str) else json.dumps(body, ensure_ascii=False)
    return {'status': status, 'text': text,
            'data': body if not isinstance(body, str) else None}


def test_invalid_username_fits_site_length_limit(example):
    assert 0 < len(example.INVALID_USERNAME) <= 30


@pytest.mark.parametrize('status, body', [
    (400, {'success': False, 'message': '用户名/邮箱或密码错误'}),
    (422, {'success': False, 'message': '用户名/邮箱或密码错误'}),
    (200, {'success': False, 'message': '用户名/邮箱或密码错误'}),
])
def test_accepts_business_error_after_token_verification(example, status, body):
    assert example._login_probe_passed(record(status, body))[0] is True


@pytest.mark.parametrize('status, body, fragment', [
    (200, {'success': False, 'message': 'Turnstile 验证失败'}, '验证失败'),
    (400, {'success': False, 'message': 'captcha invalid'}, '验证失败'),
    (500, {'success': False, 'message': '用户名/邮箱或密码错误'}, 'HTTP 500'),
    (403, '<html>Blocked</html>', '非 JSON'),
    (200, {'success': True, 'message': 'ok'}, '意外的成功响应'),
    (200, {'success': False}, '缺少错误信息'),
])
def test_rejects_verification_failure_and_non_business_responses(example, status, body, fragment):
    passed, detail = example._login_probe_passed(record(status, body))
    assert passed is False and fragment in detail


def test_expect_must_match_message(example):
    body = {'success': False, 'message': '用户名/邮箱或密码错误'}
    passed, detail = example._login_probe_passed(record(400, body), expect='密码错误')
    assert passed is True
    passed, detail = example._login_probe_passed(record(400, body), expect='频率')
    assert passed is False and '不匹配' in detail


def test_resource_filter_keeps_only_cloudflare_challenge(example):
    trim = example.trim_resources

    def call(url, **request):
        request.setdefault('method', 'GET')
        return trim(url, request)

    challenge = 'https://challenges.cloudflare.com/cdn-cgi/challenge-platform/h/g/fo'
    assert call(challenge, resource_type='xhr', method='POST') is None
    assert call('https://brunhild.challenges.cloudflare.com/cdn-cgi/x',
                resource_type='fetch') is None
    assert call('blob:https://challenges.cloudflare.com/4a2b',
                resource_type='script', mode='same-origin') is None
    assert call('https://www.nodeseek.com/cdn-cgi/challenge-platform/scripts/precursor/main.js',
                resource_type='script') is None
    assert call('https://www.nodeseek.com/assets/runtime-dom.esm-bundler-1.js',
                resource_type='script', mode='cors') is False
    assert call('https://www.nodeseek.com/assets/index-login.js',
                resource_type='script', mode='cors') is False
    assert call('https://www.nodeseek.com/static/js/icon.js',
                resource_type='script') is False
    assert call('https://fog.22112211.222/assets/main.js',
                resource_type='script', mode='cors') is False
    assert call('https://www.nodeseek.com/signIn.html',
                resource_type='document', mode='navigate') is False
    assert call('https://www.nodeseek.com/api/account/signIn',
                resource_type='fetch', method='POST') is False
    assert call('https://www.nodeseek.com/avatar/1.png',
                resource_type='image') is False


def test_turnstile_page_loads_only_cloudflare_sdk(example):
    html = example.turnstile_page('0x4AAAAAAAaNy7leGjewpVyR')
    assert '0x4AAAAAAAaNy7leGjewpVyR' in html
    assert 'https://challenges.cloudflare.com/turnstile/v0/api.js' in html
    assert 'input[name="cf-turnstile-response"]' not in html
    assert html.count('<script src=') == 1
    assert 'nodeseek.com' not in html


async def test_find_site_key_reads_html_and_known_default(example):
    class Response:
        status = 200

        def __init__(self, url, text):
            self.url, self.text = url, text

    class Page:
        def __init__(self, url, text):
            page = self
            self.url, self.text = url, text

            class Net:
                async def get(self, requested, timeout):
                    return Response(page.url, page.text)

            self.net = Net()

    key, base = await example.find_site_key(
        Page('https://example.test/login', '<script>sitekey:"0x4AAAAAAAAAAAAA1234567890"</script>'),
        'https://example.test/login')
    assert (key, base) == ('0x4AAAAAAAAAAAAA1234567890', 'https://example.test/login')
    default = 'https://www.nodeseek.com/signIn.html'
    key, base = await example.find_site_key(Page(default, '<html></html>'), default)
    assert key == example.KNOWN_SITE_KEYS['www.nodeseek.com'] and base == default
