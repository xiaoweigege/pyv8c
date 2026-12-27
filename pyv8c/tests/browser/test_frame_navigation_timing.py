"""A cross-origin frame's own navigation entry exposes its response fields."""
import json

import pytest

from pyv8c.async_api import Browser
from pyv8c.network.models import NetworkResponse

FRAME = """<!doctype html><script>
window.__nav = (() => {
  const entry = performance.getEntriesByType('navigation')[0];
  return { protocol: entry.nextHopProtocol, encoding: entry.contentEncoding,
           transfer: entry.transferSize, encoded: entry.encodedBodySize,
           decoded: entry.decodedBodySize, status: entry.responseStatus };
})();
</script>"""


async def test_cross_origin_frame_navigation_timing_matches_chrome():
    pytest.importorskip("pyv8c.pyv8", reason="native pyv8 extension is not importable")

    def loader(url, request):
        if str(url) == "http://parent.test/":
            return {"status": 200, "url": str(url),
                    "body": '<!doctype html><iframe src="http://frame.test/frame"></iframe>',
                    "headers": {"content-type": "text/html"}}
        if str(url) == "http://frame.test/frame":
            return NetworkResponse(
                url=str(url), body=FRAME, status=200,
                headers={"content-type": "text/html", "content-encoding": "gzip"},
                http_version="h2", download_size=40,
                header_size=100, response_size=140)
        return {"status": 404, "url": str(url), "body": "missing"}

    browser = (await Browser(stub_logging="off", resource_loader=loader).__aenter__())
    try:
        page = browser.new_profile().new_page()
        await page.goto("http://parent.test/", wait_until="load")
        child, = page._child_pages
        nav = json.loads(child.evaluate("JSON.stringify(window.__nav)"))
        parent = json.loads(page.evaluate("""JSON.stringify((() => {
            const entry = performance.getEntriesByType('resource')
                .find(item => item.name === 'http://frame.test/frame');
            return entry && { protocol: entry.nextHopProtocol, status: entry.responseStatus };
        })())"""))
    finally:
        await browser.close()

    assert nav == {"protocol": "h2", "encoding": "gzip", "transfer": 140,
                   "encoded": 40, "decoded": len(FRAME.encode()), "status": 200}
    assert parent == {"protocol": "", "status": 0}


async def test_a_second_frame_navigation_reuses_the_profiles_connection():
    pytest.importorskip("pyv8c.pyv8", reason="native pyv8 extension is not importable")

    def loader(url, request):
        target = str(url)
        if target in ("https://parent.test/", "https://parent.test/next"):
            frame = "first" if target.endswith("/") else "second"
            return {"status": 200, "url": target,
                    "body": f'<!doctype html><iframe src="https://geo.test/{frame}"></iframe>',
                    "headers": {"content-type": "text/html"}}
        return NetworkResponse(
            url=target, body="<!doctype html><p>frame</p>", status=200,
            headers={"content-type": "text/html"}, http_version="http/1.1")

    timing = """JSON.stringify((() => {
        const entry = performance.getEntriesByType('navigation')[0];
        return [entry.connectStart, entry.connectEnd, entry.secureConnectionStart];
    })())"""

    browser = (await Browser(stub_logging="off", resource_loader=loader).__aenter__())
    try:
        page = browser.new_profile().new_page()
        await page.goto("https://parent.test/", wait_until="load")
        first, = page._child_pages
        fresh = json.loads(first.evaluate(timing))
        await page.goto("https://parent.test/next", wait_until="load")
        second, = page._child_pages
        reused = json.loads(second.evaluate(timing))
    finally:
        await browser.close()

    assert fresh[1] > fresh[0]
    assert reused == [0, 0, 0]
