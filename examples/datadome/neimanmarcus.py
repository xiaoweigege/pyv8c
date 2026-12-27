"""用 pyv8c 生成 payload、plv3，提交一次并打印响应中的 datadome 值。"""
import argparse
import asyncio
import math
import random
from pathlib import Path
import re
import sys
from threading import Event
import time
from urllib.parse import parse_qs, urlsplit

from pyv8c.foundation import profile_path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'pyv8c'))

from loguru import logger
from pyv8c import NetworkResponse, pyv8, register_transport
from pyv8c.async_api import Browser
from pyv8c.network.curl_cffi import CurlCffiTransport

URL = 'https://www.neimanmarcus.com/'
# URL = 'https://www.cma-cgm.com.cn/'
# URL = 'https://www.cma-cgm.com/'
DEFAULT_PROXY = 'http://127.0.0.1:7890'
CHALLENGE_HOSTS = {'ct.captcha-delivery.com', 'geo.captcha-delivery.com', 'static.captcha-delivery.com'}
REQUIRED = ('payload', 'plv3')


def datadome_value(response):
    if response.status != 200:
        raise RuntimeError(f'Interstitial HTTP {response.status}: {response.text[:200]}')
    try:
        data = response.json()
    except ValueError as error:
        content_type = next((value for name, value in response.headers.items()
                             if name.lower() == 'content-type'), '(missing)')
        raise RuntimeError(f'Interstitial 返回非 JSON：HTTP 200，Content-Type={content_type}') from error
    if not isinstance(data, dict):
        raise RuntimeError('Interstitial 响应不是 JSON 对象：HTTP 200')
    assignment = data.get('cookie')
    if not isinstance(assignment, str):
        raise RuntimeError('响应缺少 DataDome Cookie')
    name, separator, value = assignment.split(';', 1)[0].partition('=')
    if name.strip() != 'datadome' or not separator or not value.strip():
        raise RuntimeError('响应缺少非空 DataDome Cookie')
    return value.strip()


def frame_shows_blocked_page(frame):
    """The captcha page is in DataDome's blocked state: no challenge controls remain."""
    if getattr(frame, 'closed', False):
        return False
    try:
        return bool(frame.evaluate("""(() => {
            if (document.readyState !== 'complete') return false;
            // Call the native DOM method instead of the document's own querySelector,
            // which the captcha script wraps to record callers as behavioural signals.
            const query = (selector) => Document.prototype.querySelector.call(document, selector);
            const support = query('#show-human-auth, [data-dd-captcha-contact-support-submit]');
            return !!support && !query('#captcha__frame, .sliderContainer, #captcha__audio');
        })()"""))
    except Exception:  # noqa: BLE001 - the frame may navigate while being polled
        return False


def _approach_points(sx, sy, travel, rnd, width, height):
    """A curved approach into the handle from elsewhere on the page."""
    ax = max(16.0, sx - max(travel, 180.0) * rnd.uniform(0.55, 1.15) - rnd.uniform(20.0, 60.0))
    ay = sy - rnd.uniform(30.0, 110.0)
    if ay < 16.0:
        ay = min(height - 16.0, sy + rnd.uniform(30.0, 110.0))
    cx1 = sx - (sx - ax) * rnd.uniform(0.35, 0.70) + rnd.uniform(-30.0, 30.0)
    cy1 = ay + (sy - ay) * rnd.uniform(0.25, 0.55) + rnd.uniform(-25.0, 25.0)
    cx2 = sx - (sx - ax) * rnd.uniform(0.08, 0.22) + rnd.uniform(-12.0, 12.0)
    cy2 = sy + rnd.uniform(-28.0, 28.0)
    # DataDome splits the pre-drag coords into segments of 50: below that the
    # pointer-move model gets fewer speed segments than a real approach.
    steps = rnd.randint(60, 84)
    exponent = rnd.uniform(1.6, 2.3)
    points = []
    for index in range(1, steps + 1):
        u = index / steps
        if index == steps:
            e = 1.0
        else:
            e = max(0.0, min(1.0, 1.0 - (1.0 - u) ** exponent + rnd.uniform(-0.02, 0.02)))
        mt = 1.0 - e
        x = mt ** 3 * ax + 3 * mt * mt * e * cx1 + 3 * mt * e * e * cx2 + e ** 3 * sx
        y = mt ** 3 * ay + 3 * mt * mt * e * cy1 + 3 * mt * e * e * cy2 + e ** 3 * sy
        if index < steps:
            x += rnd.uniform(-1.2, 1.2)
            y += rnd.uniform(-1.2, 1.2)
        points.append((max(0.0, min(width, x)), max(0.0, min(height, y))))
    return points


def _drag_points(sx, sy, ex, ey, rnd):
    """Fast direct drag: near-straight path with a slight bow and pixel tremor."""
    span_x = ex - sx
    count = rnd.randint(11, 19) if rnd.random() < 0.7 else rnd.randint(20, 39)
    bow = rnd.uniform(0.0, 7.2) * (1.0 if rnd.random() < 0.6 else -1.0)
    points = []
    for step in range(1, count + 1):
        if step == count:
            x = ex + rnd.uniform(-0.2, 0.2)
            y = ey + rnd.uniform(-0.2, 0.2)
            if points and x < points[-1][0]:
                x = points[-1][0]
        else:
            u = step / count
            eased = u * u * (3.0 - 2.0 * u)
            eased = eased * eased * (3.0 - 2.0 * eased)
            progress = 0.2 * u + 0.8 * eased
            x = sx + span_x * progress
            if points and x < points[-1][0]:
                x = points[-1][0]
            y = sy + (ey - sy) * progress + bow * math.sin(math.pi * progress) + rnd.gauss(0.0, 0.15)
        points.append((x, y))
    return points


async def _scheduled_move(mouse, points, rnd, low, high, *, coalesced_ratio=1.0):
    """Move through *points* on a jittered clock, keeping events ~11-19 ms apart."""
    extra = 0
    if coalesced_ratio > 1.0 and len(points) > 1:
        extra = min(len(points) - 1, max(0, round((coalesced_ratio - 1.0) * len(points))))
    selected = set(rnd.sample(range(1, len(points)), extra)) if extra else set()
    deadline = time.perf_counter()
    previous = None
    for index, (x, y) in enumerate(points):
        coalesced = None
        if index in selected and previous is not None:
            fraction = rnd.uniform(0.25, 0.75)
            coalesced = [(
                previous[0] + (x - previous[0]) * fraction,
                previous[1] + (y - previous[1]) * fraction,
            )]
        # Drop a large backlog after a stall instead of bursting later moves;
        # small overruns stay on the clock so normal event gaps remain intact.
        now = time.perf_counter()
        if deadline < now - 0.015:
            deadline = now
        gap = rnd.uniform(low, high)
        roll = rnd.random()
        if roll < 0.08:
            gap *= rnd.uniform(1.2, 1.7)
        elif roll < 0.10:
            gap *= rnd.uniform(2.4, 3.6)
        deadline += gap
        wait = deadline - time.perf_counter()
        if wait > 0:
            await asyncio.sleep(wait)
        if coalesced:
            await mouse.move(x, y, steps=1, coalesced=coalesced)
        else:
            await mouse.move(x, y, steps=1)
        previous = (x, y)


def _slider_geometry(frame):
    """The slider's live geometry, or ``None`` while the widget is not ready."""
    if getattr(frame, 'closed', False):
        return None
    try:
        geometry = frame.evaluate("""(() => {
            const query = (selector) => Document.prototype.querySelector.call(document, selector);
            const slider = query('.sliderContainer .slider');
            const target = query('.sliderContainer .sliderTarget');
            if (!slider || !target) return null;
            const from = slider.getBoundingClientRect();
            const to = target.getBoundingClientRect();
            if (!from.width || !from.height || !to.width || !to.height) return null;
            // The widget exists before its stylesheet settles; hit-test the handle itself
            // so the press lands on .slider rather than an overlapping instruction layer.
            const hit = document.elementFromPoint(from.x + from.width / 2, from.y + from.height / 2);
            if (!hit || !slider.contains(hit)) return null;
            return [from.x + from.width / 2, from.y + from.height / 2,
                    to.x + to.width / 2, to.y + to.height / 2, innerWidth, innerHeight];
        })()""")
    except Exception:  # noqa: BLE001 - the frame may navigate while being polled
        return None
    return geometry or None


def slider_ready(frame):
    """Whether the captcha's slider is laid out and hit-testable yet."""
    return _slider_geometry(frame) is not None


async def drag_slider(frame):
    """Drag the DataDome slider to its target; skip when absent or travel is under 20 px."""
    geometry = _slider_geometry(frame)
    if not geometry:
        return False
    start_x, start_y, end_x, end_y, width, height = geometry
    travel = end_x - start_x
    if travel < 20:
        return False
    # A quick, direct drag like a real hand: the cursor shoots past the target,
    # with only a slight bow and drift, while the handle caps at the track's end.
    rnd = random.Random()
    mouse = frame.mouse
    approach = _approach_points(start_x, start_y, travel, rnd, width, height)
    hover = [(start_x + rnd.uniform(-1.2, 1.2), start_y + rnd.uniform(-1.2, 1.2))
             for _ in range(rnd.randint(2, 4))]
    await _scheduled_move(mouse, approach + hover, rnd, 0.010, 0.020)
    await asyncio.sleep(rnd.uniform(0.05, 0.11))
    await mouse.down()
    await asyncio.sleep(rnd.uniform(0.03, 0.07))
    drag_start_y = start_y + rnd.uniform(0.0, 7.0)
    drift = rnd.uniform(2.0, 21.0) if rnd.random() < 0.62 else -rnd.uniform(2.0, 12.0)
    drag_end_y = max(4.0, min(height - 4.0, drag_start_y + drift))
    drag_end_x = min(width - 4.0, end_x + rnd.uniform(90.0, 480.0))
    ratio = (rnd.uniform(1.7, 1.95) if rnd.random() < 0.75
             else rnd.uniform(1.25, 1.6))
    await _scheduled_move(mouse, _drag_points(start_x, drag_start_y, drag_end_x, drag_end_y, rnd),
                          rnd, 0.011, 0.019, coalesced_ratio=ratio)
    await asyncio.sleep(rnd.uniform(0.03, 0.10))
    await mouse.up()
    return True


async def run(*, proxy=DEFAULT_PROXY, timeout=60):
    started = time.monotonic()
    ready = Event()
    captured = {}

    def intercept(url, request):
        target = urlsplit(url)
        if target.scheme not in {'http', 'https'}:
            return None
        if ready.is_set() or not (target.hostname in CHALLENGE_HOSTS or url == URL):
            return False
        method = request.get('method', 'GET').upper()
        if method == 'POST' and target.hostname == 'geo.captcha-delivery.com' and target.path == '/interstitial/':
            body = request.get('body') or ''
            if isinstance(body, bytes):
                body = body.decode('utf-8')
            captured.update(url=url, body=body, headers=dict(request.get('headers') or {}))
            ready.set()
            # 保留原案例的提交边界：拦下这次请求，再由宿主原样发送一次。
            return {'status': 400, 'body': '{"error":"request captured"}',
                    'headers': {'content-type': 'application/json'}}
        if target.path.startswith('/captcha/'):
            logger.warning(target.path)
        #     captured['error'] = '站点改为交互验证码，本例仅处理 interstitial'
        #     ready.set()
        #     return False

    class Transport(CurlCffiTransport):
        async def _single_call(self, request):
            response = await super()._single_call(request)
            if request.url == URL and not ready.is_set():
                if response.status == 200:
                    captured['error'] = '首页未下发 interstitial，无法生成当次 payload 和 plv3'
                    ready.set()
                    return NetworkResponse(url=URL, body='<!doctype html><title>Initial response captured</title>',
                                           headers={'content-type': 'text/html'})
                if response.status != 403 or not re.search(r'\bvar\s+dd\s*=', response.text):
                    captured['error'] = f'未收到 dd interstitial，HTTP {response.status}'
                    ready.set()
            return response

    register_transport('datadome-demo', Transport, proxy=True)
    async with asyncio.timeout(timeout), Browser(
            environment=profile_path("darwin"),
            geoip=True,
            proxy=proxy, cache=False, resource_interceptor=intercept,
            http_engine='datadome-demo',
            webgl_backend='angle',
            http_options={'impersonate': 'chrome152_macos', 'timeout': 20, 'verify': False},

    ) as browser:
        # profile = browser.new_profile()
        # page = profile.new_page()

        page = (await browser.new_profile_async()).new_page()


        await page.goto(URL, wait_until='domcontentloaded', timeout=timeout)
        while not ready.is_set():
            await page.sleep(.1)
        if captured.get('error'):
            raise RuntimeError(captured['error'])
        params = parse_qs(captured['body'], keep_blank_values=True)
        missing = [name for name in REQUIRED if len(params.get(name, [])) != 1 or not params[name][0]]
        if missing:
            raise RuntimeError('缺少 SDK 参数：' + ', '.join(missing))
        payload, plv3 = params['payload'][0], params['plv3'][0]
        logger.info('payload: {}', payload)
        logger.info('plv3: {}', plv3)
        response = await page.net.post(captured['url'], data=captured['body'],
                                       headers=captured['headers'], timeout=20)
        # print(response.text)
        info = response.json()
        view = info['view']
        datadome = datadome_value(response)
        logger.info(f'view: {view} datadome: {datadome}')
        return {'payload': payload, 'plv3': plv3, 'datadome': datadome,
                'elapsed': round(time.monotonic() - started, 2)}


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--proxy', default=DEFAULT_PROXY, help='代理地址；传 none 表示直连')
    parser.add_argument('--timeout', type=float, default=60)
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error('--timeout 必须为正数')
    proxy = None if args.proxy.lower() in {'none', ''} else args.proxy
    logger.remove()
    logger.add(sys.stdout, level='INFO', filter=lambda record: record['name'] == __name__)
    try:
        await run(proxy=proxy, timeout=args.timeout)
    except (Exception, pyv8.JSException, pyv8.JavaScriptTerminated) as error:
        logger.error('运行失败：{}: {}', type(error).__name__, error)
        return 1
    return 0


if __name__ == '__main__':
    raise SystemExit(asyncio.run(main()))
