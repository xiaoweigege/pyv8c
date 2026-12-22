"""Run the same behavioral checks used by the installed wheel verifier."""

import asyncio
import json
import threading
from concurrent.futures import ThreadPoolExecutor

from pyv8c import Browser, NativeError, Response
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
test_messaging = wheel.check_messaging
test_stylesheets = wheel.check_stylesheets


def test_storage_lifetimes_and_atomic_writes():
    def loader(_request):
        return Response(200, b"<!doctype html><body>")

    origin = "https://fixture.invalid/"
    with Browser() as browser:
        profile = browser.new_profile(loader=loader)
        a, b = profile.new_page(), profile.new_page()
        other = browser.new_profile(loader=loader).new_page()
        for page in [a, b, other]:
            page.goto(origin)
        result = a.evaluate(r"""
            const s = localStorage, key = '\ud800\n"';
            s[key] = '\udfff'; s.k = 1; sessionStorage.k = 2;
            const frame = document.body.appendChild(document.createElement('iframe'));
            const child = frame.contentWindow.localStorage;
            let quota, retired;
            try { s.k = 'x'.repeat(5 * 1024 * 1024) } catch (e) { quota = e.name }
            try { child.k = { toString() { frame.remove(); return 'late' } } }
            catch (e) { retired = e.name }
            JSON.stringify([quota, retired, s.k, s.getItem(key).charCodeAt(0),
                            Object.keys(s).includes(key), s.length])
        """)
        assert json.loads(result) == ["QuotaExceededError", "SecurityError", "1", 0xDFFF, True, 2]
        read = "JSON.stringify([localStorage.k, sessionStorage.k])"
        assert json.loads(b.evaluate(read)) == ["1", None]
        assert json.loads(other.evaluate(read)) == [None, None]
        with ThreadPoolExecutor(2) as pool:
            writes = [
                pool.submit(p.evaluate, f"localStorage['p{i}'] = {i}") for i, p in enumerate((a, b))
            ]
            assert [r.result(timeout=5) for r in writes] == ["0", "1"]
        a.goto("https://other.invalid/")
        assert json.loads(a.evaluate(read)) == [None, None]
        a.goto(origin + "again")
        assert json.loads(a.evaluate(read)) == ["1", "2"]
        assert a.evaluate("localStorage.p0 + localStorage.p1") == "01"
        a.close()
        b.close()
        reopened = profile.new_page()
        reopened.goto(origin)
        assert json.loads(reopened.evaluate(read)) == ["1", None]


def test_style_lifetime_after_adoption():
    with Browser() as browser:
        page = browser.new_page()
        result = page.evaluate("""
            const frame = document.body.appendChild(document.createElement('iframe'));
            const child = frame.contentDocument;
            const box = child.body.appendChild(child.createElement('div'));
            box.style = 'width: 17px';
            const inline = box.style, live = frame.contentWindow.getComputedStyle(box);
            const rects = box.getClientRects(), records = [];
            const foreign = inline instanceof frame.contentWindow.CSSStyleDeclaration &&
                !(inline instanceof CSSStyleDeclaration);
            document.body.appendChild(document.adoptNode(box));
            frame.remove();
            const observer = new MutationObserver(rs => {
                for (const r of rs) records.push([r.target === box, r.attributeName, r.oldValue]);
            });
            observer.observe(box, {attributes: true, attributeOldValue: true});
            let calls = 0, invalid, readonly;
            const value = {toString() { calls++; return '23px' }};
            try { getComputedStyle(document, value) } catch (e) { invalid = e.name }
            inline.extra = value;
            inline.width = value;
            try { live.width = '31px' } catch (e) { readonly = e.name }
            JSON.stringify({
                identity: [foreign, inline === box.style, inline.extra === value],
                conversion: [calls, invalid, readonly],
                live: [inline[0], inline.width, live.width],
                geometry: [rects[0].width, box.getBoundingClientRect().width],
            })
        """)
        assert json.loads(result) == {
            "identity": [True, True, True],
            "conversion": [1, "TypeError", "NoModificationAllowedError"],
            "live": ["width", "23px", "23px"],
            "geometry": [17, 23],
        }
        assert json.loads(page.evaluate("JSON.stringify(records)")) == [
            [True, "style", "width: 17px;"]
        ]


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

        # A parent handler can still observe a child's network error during replacement.
        for signal in entered, release, returned, delivered:
            signal.clear()
        page = profile.new_page()
        page.goto("https://fixture.invalid/start")
        try:
            page.evaluate("""
                const frame = document.body.appendChild(document.createElement('iframe'));
                const old = frame.contentDocument, ErrorType = frame.contentWindow.TypeError;
                const sequence = [];
                frame.contentWindow.fetch('/blocked').then(() => document.hasFocus(), e => {
                    sequence.push(e instanceof ErrorType, frame.contentDocument === old);
                });
                frame.addEventListener('load', () => { sequence.push('load'); document.title; });
            """)
            assert entered.wait(3)
            page.evaluate(
                "frame.srcdoc = '<p>next</p>'; queueMicrotask(() => sequence.push('micro'))"
            )
            assert delivered.wait(3)
            assert page.evaluate("sequence.join()") == "micro,true,true,load"
        finally:
            release.set()
        assert returned.wait(3)
        assert not stale.is_set()
        page.close()


def test_document_resource_cancellation():
    entered, release, returned = threading.Event(), threading.Event(), threading.Event()
    stale = threading.Event()
    base = "https://fixture.invalid/"

    def load(request):
        path = request.url.removeprefix(base)
        if path in ("pending.js", "pending.html", "pending.css"):
            entered.set()
            if not release.wait(5):
                raise TimeoutError("owner did not cancel the pending document resource")
            returned.set()
            if path == "pending.css":
                return Response(200, b"body{color:red}", (("content-type", b"text/css"),))
            body = b"document.hasFocus()"
            if path.endswith(".html"):
                body = b"<script>" + body + b"</script>"
            return Response(200, body)
        return Response(
            200,
            {
                "script": b"<script src='pending.js'></script><i id='later'></i>",
                "frame": b"<iframe id='child' src='pending.html'></iframe>",
                "style": (
                    b"<link id='child' rel='stylesheet' href='pending.css'>"
                    b"<script>window.resumed = true</script>"
                ),
                "spin": b"<body><script>document.title;while(true){}</script><script>document.hasFocus()</script>",
                "recover.js": b"document.title",
                "next": b"<script>window.fresh = true</script>",
            }[path],
        )

    with Browser() as browser, ThreadPoolExecutor(max_workers=1) as pool:
        profile = browser.new_profile(loader=load)

        @profile.web_api_overrides.method("Document", "hasFocus")
        def unexpected():
            stale.set()
            return False

        progress = threading.Event()

        @profile.web_api_overrides.getter("Document", "title")
        def mark():
            progress.set()
            return ""

        for resource, action in (
            ("script", "navigate"),
            ("frame", "remove"),
            ("frame", "close"),
            ("style", "remove"),
        ):
            for signal in entered, release, returned:
                signal.clear()
            page = profile.new_page()
            pending = pool.submit(page.goto, base + resource, 6)
            try:
                assert entered.wait(3)
                assert not pending.done()
                if resource == "script":
                    assert (
                        page.evaluate(
                            "document.readyState === 'loading' && !document.getElementById('later')",
                            timeout=2,
                        )
                        == "true"
                    )
                if resource == "style":
                    blocked = page.evaluate("""
                        const link = document.getElementById('child');
                        link.addEventListener('load', () => document.hasFocus());
                        link.addEventListener('error', () => document.hasFocus());
                        document.readyState === 'loading' && !window.resumed && link.sheet === null
                    """)
                    assert blocked == "true"
                if action == "remove":
                    page.evaluate("document.getElementById('child').remove()", timeout=2)
                    assert pending.result(timeout=2) == base + resource
                    if resource == "style":
                        assert page.evaluate("resumed && !document.styleSheets.length") == "true"
                    else:
                        assert page.evaluate("window.length") == "0"
                else:
                    if action == "navigate":
                        page.goto(base + "next", timeout=2)
                    else:
                        page.close()
                    try:
                        pending.result(timeout=2)
                    except NativeError:
                        pass
                    else:
                        raise AssertionError("retired navigation reported success")
            finally:
                release.set()
            assert returned.wait(3)
            if action == "close":
                page = profile.new_page()
            if action != "navigate":
                page.goto(base + "next")
            assert page.evaluate("fresh && document.readyState === 'complete'") == "true"
            assert not stale.is_set()
            page.close()

        # Interrupting a parser script cancels its continuation, not the
        # ability to execute new dynamic scripts on the committed document.
        page = profile.new_page()
        try:
            page.goto(base + "spin", timeout=1)
        except TimeoutError:
            assert progress.is_set()
        else:
            raise AssertionError("interrupted script reported a successful navigation")
        progress.clear()
        page.evaluate("""
            const dynamic = document.createElement('script');
            dynamic.src = 'recover.js'; document.body.append(dynamic);
        """)
        assert progress.wait(2)
        assert not stale.is_set()


def test_async():
    asyncio.run(wheel.check_async())
