"""``DeviceBoundSessionRegistrationObserver`` lifecycle and local source hook."""

import json

from pyv8c.async_api import Browser
from pyv8c.engine.idl import idl_path
from pyv8c.web.bom.device_bound_sessions import notify_device_bound_session_registered


async def test_constructor_errors_match_chrome():
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment={"timezone": "UTC"},
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="https://example.test/",
                                wait_until="commit"))
        result = json.loads(page.evaluate("""JSON.stringify((() => {
            const out = {};
            const run = (name, fn) => {
                try { out[name] = fn(); }
                catch (e) { out[name] = [e.name, e.message]; }
            };
            run('noarg', () => new DeviceBoundSessionRegistrationObserver());
            run('null', () => new DeviceBoundSessionRegistrationObserver(null));
            run('num', () => new DeviceBoundSessionRegistrationObserver(5));
            run('badopt', () => new DeviceBoundSessionRegistrationObserver(() => {}, 5));
            run('badsig', () => new DeviceBoundSessionRegistrationObserver(
                () => {}, {signal: 5}));
            run('ok', () => {
                const o = new DeviceBoundSessionRegistrationObserver(() => {});
                return [o.observe(), o.disconnect(), o.observe()];
            });
            return out;
        })())"""))
        prefix = "Failed to construct 'DeviceBoundSessionRegistrationObserver': "
        assert result["noarg"] == [
            "TypeError", prefix + "1 argument required, but only 0 present."]
        assert result["null"] == ["TypeError", prefix + "parameter 1 is not of type 'Function'."]
        assert result["num"] == ["TypeError", prefix + "parameter 1 is not of type 'Function'."]
        assert result["badopt"] == [
            "TypeError",
            prefix + "The provided value is not of type "
                     "'DeviceBoundSessionRegistrationObserverOptions'."]
        assert result["badsig"] == [
            "TypeError",
            prefix + "Failed to read the 'signal' property from "
                     "'DeviceBoundSessionRegistrationObserverOptions': "
                     "Failed to convert value to 'AbortSignal'."]
        assert result["ok"] == [None, None, None]
    finally:
        (await browser.close())


async def test_observe_disconnect_and_source_notifications():
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment={"timezone": "UTC"},
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="https://example.test/",
                                wait_until="commit"))
        page.evaluate("""(() => {
            window.__got = [];
            window.__observer = new DeviceBoundSessionRegistrationObserver((sessions, observer) => {
                window.__got.push([sessions, observer === window.__observer]);
            });
            window.__closed = new DeviceBoundSessionRegistrationObserver(() => {
                window.__got.push('closed-called');
            });
            const c = new AbortController();
            c.abort('no');
            window.__aborted = new DeviceBoundSessionRegistrationObserver(
                () => window.__got.push('aborted-called'), {signal: c.signal});
            window.__observer.observe();
            window.__closed.observe();
            window.__aborted.observe();
            window.__closed.disconnect();
        })()""")
        assert notify_device_bound_session_registered(page.window, {
            "sessionId": "session-1",
            "refreshURL": "https://example.test/refresh",
            "creationTime": 123.5,
        }) is True
        (await page.run_until_idle())
        got = json.loads(page.evaluate("JSON.stringify(window.__got)"))
        assert got == [[[{
            "sessionId": "session-1",
            "refreshURL": "https://example.test/refresh",
            "creationTime": 123.5,
        }], True]]
        page.evaluate("window.__closed.disconnect()")
        assert notify_device_bound_session_registered(page.window, {
            "sessionId": "session-2", "refreshURL": "", "creationTime": 0,
        }) is True
        (await page.run_until_idle())
        got = json.loads(page.evaluate("JSON.stringify(window.__got)"))
        assert len(got) == 2 and got[1][0][0]["sessionId"] == "session-2"
    finally:
        (await browser.close())
