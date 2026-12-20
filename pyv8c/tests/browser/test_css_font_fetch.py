"""An external stylesheet fetches the one remote face the document actually uses.

Chrome requests the first supported ``url()`` after a ``local()`` miss, resolves it
against the stylesheet, and sends that request as a CSS font: ``Accept: */*``,
``cors``, the document's ``Origin``, and the stylesheet as ``Referer``. A face the
page never names, a ``local()`` the machine already has, and ``format('ttf')`` stay
on the sheet.
"""

import json

from pyv8c.async_api import Browser
from pyv8c.foundation.system_fonts import FontRecord
from pyv8c.web.dom.fonts import remote_font_url

PAGE = "https://geo.example.com/interstitial/"
SHEET = "https://static.example.com/fonts/font-face.css"
WOFF2 = "https://static.example.com/fonts/roboto.woff2"

SHEET_CSS = """
@font-face {
  font-family: "ZzPyv8cFace";
  font-style: normal;
  font-weight: 400;
  src: local("ZzPyv8cFace"), /* gap */ url("./roboto.woff2") format("woff2"),
       url("./roboto.woff") format("woff");
}
@font-face {
  font-family: "ZzPyv8cFace-Bold";
  font-style: normal;
  font-weight: 400;
  src: local("ZzPyv8cFace-Bold"), url("./Roboto-Bold.ttf") format("ttf");
}
"""

USED = """<!doctype html><head>
<link rel="stylesheet" href="%s">
<style>
*, *::before, *::after { font-family: ZzPyv8cFace, Verdana, Arial; font-weight: 400; }
</style>
</head><body>face</body>""" % SHEET

UNUSED = """<!doctype html><head>
<link rel="stylesheet" href="%s">
<style>
body { font-family: Verdana, Arial; font-weight: 400; }
</style>
</head><body>plain</body>""" % SHEET


def _headers(request):
    raw = request.get("headers") if isinstance(request, dict) else {}
    return {str(name).lower(): str(value) for name, value in (raw or {}).items()}


def _loader(records, html):
    def load(url, request):
        target = str(url)
        records.append({"url": target, "headers": _headers(request)})
        if target == SHEET:
            return {"body": SHEET_CSS, "headers": {"content-type": "text/css"}}
        if target == WOFF2:
            return {
                "body": b"wOF2",
                "headers": {
                    "content-type": "font/woff2",
                    "access-control-allow-origin": "*",
                },
            }
        return {"body": html, "headers": {"content-type": "text/html"}}

    return load


async def _open(html):
    records = []
    browser = await Browser(
        stub_logging="off", threaded_loaders=True, real_network=False,
        resource_loader=_loader(records, html),
    ).__aenter__()
    try:
        page = browser.new_profile().new_page()
        await page.goto(PAGE)
        await page.run_until_idle(timeout=5)
        reading = json.loads(page.evaluate("""JSON.stringify((() => {
            const fonts = performance.getEntriesByType('resource')
                .filter(entry => entry.name.indexOf('roboto') >= 0)
                .map(entry => ({
                    name: entry.name,
                    type: entry.initiatorType,
                    blocking: entry.renderBlockingStatus,
                }));
            return {ready: document.readyState, fonts: fonts};
        })())"""))
    finally:
        await browser.close()
    return records, reading


def _font_urls(records):
    return [item["url"] for item in records if "/fonts/roboto" in item["url"] or item["url"].endswith(".ttf")]


def test_a_local_hit_or_a_ttf_hint_selects_no_remote_file():
    installed = (FontRecord("Roboto", "Roboto Regular", "Roboto", "Regular", "Roboto.ttf"),)
    listed = "local('Roboto'), url('./roboto.woff2') format('woff2')"
    assert remote_font_url(listed, installed) is None
    assert remote_font_url("url('./Roboto-Bold.ttf') format('ttf')", ()) is None
    commented = "local('MissingFace'), /* gap */ url('./roboto.woff2') format('woff2'), url('./roboto.woff') format('woff')"
    assert remote_font_url(commented, ()) == "./roboto.woff2"


async def test_a_used_face_fetches_only_its_first_supported_file():
    records, reading = await _open(USED)
    assert _font_urls(records) == [WOFF2], records
    font = next(item for item in records if item["url"] == WOFF2)
    headers = font["headers"]
    assert headers["accept"] == "*/*", headers
    assert headers["sec-fetch-dest"] == "font", headers
    assert headers["sec-fetch-mode"] == "cors", headers
    assert headers["sec-fetch-site"] == "same-site", headers
    assert headers["origin"] == "https://geo.example.com", headers
    assert headers["referer"] == SHEET, headers
    assert reading["ready"] == "complete", reading
    assert reading["fonts"] == [{
        "name": WOFF2,
        "type": "css",
        "blocking": "non-blocking",
    }], reading


async def test_an_unused_family_does_not_fetch_its_file():
    records, reading = await _open(UNUSED)
    assert _font_urls(records) == [], records
    assert any(item["url"] == SHEET for item in records), records
    assert reading["fonts"] == [], reading
    assert reading["ready"] == "complete", reading
