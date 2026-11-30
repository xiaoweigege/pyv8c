"""BroadcastChannel stays on one Profile and clones across isolates."""
import json

from loguru import logger

from pyv8c.async_api import Browser


async def _page(browser, url="https://probe.test/"):
    page = browser.new_profile().new_page()
    (await page.set_content("<body></body>", url=url, wait_until="commit"))
    return page


async def test_a_broadcast_is_a_copy_taken_when_it_is_posted(page):
    """The receiver sees the snapshot, and the sender does not hear itself."""
    page.evaluate("""(() => {
        const a = new BroadcastChannel('c');
        const b = new BroadcastChannel('c');
        window.__seen = null;
        window.__self = 0;
        a.onmessage = () => { window.__self += 1; };
        b.onmessage = event => { window.__seen = event.data; };
        const payload = {n: 1};
        a.postMessage(payload);
        payload.n = 99;
    })()""")
    (await page.run_until_idle(timeout=1))
    assert page.evaluate("window.__seen") == {"n": 1}
    assert page.evaluate("window.__self") == 0


async def test_broadcasting_a_function_is_a_data_clone_error(page):
    answer = page.evaluate("""(() => {
        const channel = new BroadcastChannel('c');
        try { channel.postMessage(() => 1); return 'no throw'; }
        catch (error) { return error.name + ': ' + error.message; }
    })()""")
    assert answer.startswith("DataCloneError:")
    assert "could not be cloned" in answer


async def test_two_browsers_do_not_share_a_broadcast_channel():
    first = (await Browser(stub_logging="off", real_network=False).__aenter__())
    second = (await Browser(stub_logging="off", real_network=False).__aenter__())
    try:
        page_a = (await _page(first))
        page_b = (await _page(second))
        page_a.evaluate("""(() => {
            const channel = new BroadcastChannel('iso');
            window.__seen = [];
            channel.onmessage = event => window.__seen.push(event.data);
        })()""")
        page_b.evaluate("new BroadcastChannel('iso').postMessage('from-b')")
        (await page_a.run_until_idle(timeout=1))
        (await page_b.run_until_idle(timeout=1))
        assert page_a.evaluate("window.__seen") == []
    finally:
        (await first.close())
        (await second.close())


async def test_two_profiles_of_one_browser_do_not_share_a_broadcast_channel():
    browser = (await Browser(stub_logging="off", real_network=False).__aenter__())
    try:
        page_a = (await _page(browser))
        page_b = (await _page(browser))
        page_a.evaluate("""(() => {
            const channel = new BroadcastChannel('iso');
            window.__seen = [];
            channel.onmessage = event => window.__seen.push(event.data);
        })()""")
        page_b.evaluate("new BroadcastChannel('iso').postMessage('from-b')")
        (await page_a.run_until_idle(timeout=1))
        (await page_b.run_until_idle(timeout=1))
        assert page_a.evaluate("window.__seen") == []
    finally:
        (await browser.close())


async def test_a_worker_and_its_page_clone_broadcast_payloads():
    """Window and worker share a Profile channel, each with its own isolate copy."""
    browser = (await Browser(stub_logging="off", real_network=False).__aenter__())
    messages = []
    token = logger.add(lambda message: messages.append(str(message).strip()), format="{message}")
    try:
        page = (await _page(browser))
        source = ("const channel = new BroadcastChannel('w');"
                  "channel.onmessage = event => {"
                  "  channel.postMessage({n: event.data.n, from: 'worker'});"
                  "};"
                  "postMessage('ready');")
        page.evaluate("""(() => {
            window.result = null;
            const channel = new BroadcastChannel('w');
            channel.onmessage = event => { window.result = event.data; };
            const worker = new Worker(URL.createObjectURL(new Blob([%s], {type: 'text/javascript'})));
            worker.onmessage = () => { channel.postMessage({n: 1}); };
        })()""" % json.dumps(source))
        (await page.wait_for("result !== null", timeout=5))
        assert page.evaluate("window.result") == {"n": 1, "from": "worker"}
        assert not any("another isolate" in line for line in messages), messages
    finally:
        logger.remove(token)
        (await browser.close())
