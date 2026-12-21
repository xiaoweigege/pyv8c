"""Run the same behavioral checks used by the installed wheel verifier."""

import asyncio
import threading

from pyv8c import Browser, Response
from src.tests import wheel

test_isolation = wheel.check_sync
test_overrides = wheel.check_override_contracts
test_close_races = wheel.check_close
test_callbacks = wheel.check_callbacks
test_requests = wheel.check_requests
test_navigation = wheel.check_navigation
test_data_objects = wheel.check_data_objects
test_dom_events = wheel.check_dom_events
test_timers = wheel.check_timers


def test_fetch_cancellation_and_retirement():
    entered, release, returned = threading.Event(), threading.Event(), threading.Event()
    stale, delivered = threading.Event(), threading.Event()
    cookies = []

    def load(request):
        if request.url.endswith("/blocked"):
            entered.set()
            if not release.wait(5):
                raise TimeoutError("owner did not release the pending request")
            returned.set()
            return Response(200, b"late", (("set-cookie", b"late=1; Path=/"),))
        if request.url.endswith("/live"):
            cookies.append(dict(request.headers).get("cookie"))
            return Response(200, b"done")
        return Response(200, b"<title>start</title>")

    with Browser() as browser:
        profile = browser.new_profile(loader=load)

        @profile.web_api_overrides.method("Document", "hasFocus")
        def unexpected():
            stale.set()
            return False

        @profile.web_api_overrides.getter("Document", "title")
        def complete():
            delivered.set()
            return ""

        for action in ("abort", "navigate", "close"):
            for signal in entered, release, returned, delivered:
                signal.clear()
            page = profile.new_page()
            page.goto("https://fixture.invalid/start")
            try:
                page.evaluate("""
                    const control = new AbortController();
                    fetch('/blocked', { signal: control.signal }).then(
                        () => document.hasFocus(),
                        error => {
                            if (!control.signal.aborted) document.hasFocus();
                            globalThis.reason = error.name;
                        }
                    );
                """)
                assert entered.wait(3)
                assert page.evaluate("6 * 7", timeout=2) == "42"
                if action == "abort":
                    page.evaluate("control.abort()")
                    assert page.evaluate("reason") == "AbortError"
                elif action == "navigate":
                    page.goto("https://fixture.invalid/next", timeout=2)
                else:
                    page.close()
            finally:
                release.set()
            assert returned.wait(3)
            if action == "close":
                page = profile.new_page()
                page.goto("https://fixture.invalid/next")
            page.evaluate("""
                fetch('/live').then(r => r.text()).then(text => {
                    globalThis.body = text;
                    document.title;
                });
            """)
            assert delivered.wait(3)
            assert page.evaluate("body") == "done"
            assert not stale.is_set()
            page.close()
        assert cookies == [None, None, None]


def test_async():
    asyncio.run(wheel.check_async())
