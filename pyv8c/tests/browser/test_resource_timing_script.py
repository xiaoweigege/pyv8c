"""Script-issued requests and preloading links leave resource timing entries.

Chrome records an entry for every ``fetch``, ``XMLHttpRequest`` and
``sendBeacon`` with the initiator type a challenge checks (``fetch``,
``xmlhttprequest``, ``beacon``), and a ``<link rel=preload>`` leaves one with
``link`` whatever ``as`` names. A challenge that inspects its own requests in
``performance.getEntriesByType('resource')`` sees those entries.
"""

import asyncio
import json
import time

from pyv8c.async_api import Browser

PAGE = "https://probe.test/page"
SCRIPT_PAGE = """<!doctype html><body><script>
window.__results = [];
fetch('/fetched').then(function (r) { return r.text(); }).then(function () {
  window.__results.push('fetch');
  return new Promise(function (resolve) {
    var xhr = new XMLHttpRequest();
    xhr.open('GET', '/xhr');
    xhr.onload = function () { window.__results.push('xhr'); resolve(); };
    xhr.send();
  });
}).then(function () {
  window.__results.push('beacon:' + navigator.sendBeacon('/beacon', 'hi'));
});
</script></body>"""

PRELOAD_PAGE = """<!doctype html><head>
<link rel="preload" as="image" href="/preloaded.png">
<link rel="preload" as="fetch" href="/preloaded.json">
</head><body></body>"""

WORKER_SOURCE = ("fetch('https://probe.test/worker-data.json').then(function (r) { return r.text(); })"
                 ".then(function (text) {"
                 " self.postMessage(JSON.stringify({text: text,"
                 " entries: performance.getEntriesByType('resource').map(function (e) {"
                 " return [e.name, e.initiatorType]; })})); })"
                 ".catch(function (error) { self.postMessage('failed:' + error.name); });")


def _load(url, request):
    target = str(url)
    if target.endswith('/worker-data.json'):
        return {"body": "worker-data", "headers": {"content-type": "application/json"}}
    if target.endswith('.png'):
        return {"body": b"\x89PNG", "headers": {"content-type": "image/png"}}
    if target.endswith('.json'):
        return {"body": "{}", "headers": {"content-type": "application/json"}}
    if target.endswith('/page') or target.endswith('/preload'):
        return {"body": SCRIPT_PAGE if target.endswith('/page') else PRELOAD_PAGE,
                "headers": {"content-type": "text/html"}}
    if target.endswith('/worker'):
        html = """<!doctype html><body><script>
window.__seen = [];
var worker = new Worker(URL.createObjectURL(new Blob([__SOURCE__],
  {type: 'text/javascript'})));
worker.onmessage = function (event) { window.__seen.push(String(event.data)); };
</script></body>""".replace("__SOURCE__", json.dumps(WORKER_SOURCE).replace("</", "<\\/"))
        return {"body": html, "headers": {"content-type": "text/html"}}
    return {"body": "ok", "headers": {"content-type": "text/plain"}}


async def _pump(page, seconds=0.5):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            await page.run_until_idle(timeout=0)
        except BaseException:  # noqa: BLE001
            pass
        await asyncio.sleep(0.01)


async def _entries(page, path):
    raw = page.evaluate("""JSON.stringify((() => {
        const out = {};
        performance.getEntriesByType('resource').forEach(entry => {
            out[new URL(entry.name).pathname] = {
                name: entry.name,
                type: entry.initiatorType,
                status: entry.responseStatus,
                duration: entry.duration,
                encoded: entry.encodedBodySize,
                decoded: entry.decodedBodySize,
                blocking: entry.renderBlockingStatus,
            };
        });
        return out;
    })())""")
    return json.loads(raw)


async def test_fetch_xhr_and_beacon_leave_resource_entries():
    browser = await Browser(stub_logging="off", threaded_loaders=True, real_network=False,
                            resource_loader=_load).__aenter__()
    try:
        page = browser.new_profile().new_page()
        await page.goto(PAGE)
        await _pump(page)
        results = json.loads(page.evaluate("JSON.stringify(window.__results)"))
        entries = await _entries(page, PAGE)
        assert results == ["fetch", "xhr", "beacon:true"], results
        assert entries["/fetched"]["type"] == "fetch", entries
        assert entries["/xhr"]["type"] == "xmlhttprequest", entries
        assert entries["/beacon"]["type"] == "beacon", entries
        for path in ("/fetched", "/xhr", "/beacon"):
            assert entries[path]["name"].startswith("https://probe.test/"), entries[path]
            assert entries[path]["status"] == 200, entries[path]
            assert entries[path]["duration"] >= 0, entries[path]
    finally:
        await browser.close()


async def test_link_preloads_report_link_as_initiator():
    browser = await Browser(stub_logging="off", threaded_loaders=True, real_network=False,
                            resource_loader=_load).__aenter__()
    try:
        page = browser.new_profile().new_page()
        await page.goto("https://probe.test/preload")
        await _pump(page)
        entries = await _entries(page, "https://probe.test/preload")
        assert entries["/preloaded.png"]["type"] == "link", entries
        assert entries["/preloaded.png"]["blocking"] == "non-blocking", entries
        assert entries["/preloaded.json"]["type"] == "link", entries
    finally:
        await browser.close()


async def test_a_worker_fetch_is_timed_in_the_worker_realm():
    browser = await Browser(stub_logging="off", threaded_loaders=True, real_network=False,
                            resource_loader=_load).__aenter__()
    try:
        page = browser.new_profile().new_page()
        await page.goto("https://probe.test/worker")
        await _pump(page, 0.8)
        seen = json.loads(page.evaluate("JSON.stringify(window.__seen)"))
        assert len(seen) == 1, seen
        message = json.loads(seen[0])
        assert message["text"] == "worker-data", message
        assert message["entries"] == [["https://probe.test/worker-data.json", "fetch"]], message
    finally:
        await browser.close()
