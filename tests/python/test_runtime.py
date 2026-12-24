"""Run the same behavioral checks used by the installed wheel verifier."""

import asyncio
import json
import threading
from concurrent.futures import ThreadPoolExecutor

import pytest

from pyv8c import Browser, NativeError, Response
from pyv8c.async_api import Browser as AsyncBrowser
from src.tests import wheel

test_isolation = wheel.check_sync
test_evaluate_contracts = wheel.check_evaluate_contracts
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


def test_resource_handoff_keeps_clone_bytes_and_headers_after_consumption():
    completed = threading.Event()
    payload = bytes([0, 1, 128, 255]) * (256 * 1024)

    def loader(request):
        if request.url.endswith("/bytes"):
            return Response(201, payload, (("x-byte", bytes([255])),))
        return Response(200, b"<body>ready</body>")

    with Browser() as browser:
        profile = browser.new_profile(loader=loader)

        @profile.web_api_overrides.method("Document", "hasFocus")
        def finish():
            completed.set()
            return True

        page = profile.new_page()
        for _ in range(3):
            page.goto("https://fixture.invalid/start")
            completed.clear()
            page.evaluate("""
                fetch('/bytes').then(async response => {
                    const clone = response.clone();
                    const writable = new Uint8Array(await response.arrayBuffer());
                    writable[0] = 77;
                    const original = new Uint8Array(await clone.arrayBuffer());
                    globalThis.handoff = [response.status, response.headers.get('x-byte'),
                        original.byteLength, original[0], original[2], original[original.length - 1],
                        response.bodyUsed, clone.bodyUsed].join('|');
                    document.hasFocus();
                });
            """)
            assert completed.wait(3)
            assert page.evaluate("handoff") == "201|ÿ|1048576|0|128|255|true|true"


def test_close_retries_failed_child_and_rejects_new_work():
    async def scenario():
        browser = AsyncBrowser()
        page = await browser.new_page()
        other = await browser.new_page()
        close = page._native.close
        attempts = 0

        def fail_once():
            nonlocal attempts
            attempts += 1
            if attempts == 1:
                raise NativeError("join failed")
            close()

        page._native.close = fail_once
        with pytest.raises(NativeError, match="join failed"):
            await browser.close()
        with pytest.raises(NativeError, match="closed"):
            await page.profile.new_page()
        with pytest.raises(NativeError, match="closed"):
            await other.evaluate("1")
        await asyncio.gather(browser.close(), browser.close())
        assert attempts == 2

    asyncio.run(scenario())

    # Trace startup takes Browser state while new_page owns Profile state.
    # Closing must release Browser state before waiting for that Profile.
    with Browser() as browser, ThreadPoolExecutor(max_workers=2) as pool:
        profile = browser.new_profile()
        entered, release, closing = threading.Event(), threading.Event(), threading.Event()
        ensure = browser._ensure_trace_logging
        close = profile.close

        def start_trace():
            entered.set()
            assert release.wait(3)
            ensure()

        def close_profile():
            closing.set()
            close()

        browser._ensure_trace_logging = start_trace
        profile.close = close_profile
        pending = pool.submit(profile.new_page, trace=True)
        try:
            assert entered.wait(3)
            shutdown = pool.submit(browser.close)
            assert closing.wait(3)
        finally:
            release.set()
        with pytest.raises(NativeError, match="closed"):
            pending.result(timeout=3)
        shutdown.result(timeout=3)


def test_transport_snapshots_and_profile_isolation(tmp_path):
    source = tmp_path / "transport.json"
    source.write_text('{"read_timeout_ms":500}')
    with Browser(transport=source) as browser:
        capabilities = browser.transport_capabilities
        assert capabilities["tls_fields"][-1] == "grease"
        assert capabilities["certificate_compression"] == ["brotli"]
        assert capabilities["alpn_protocols"] == ["h2", "http/1.1"]
        assert capabilities["alps_protocols"] == ["h2", "http/1.1"]
        assert {"mldsa44", "mldsa65", "mldsa87"} <= set(capabilities["sigalgs"])
        assert capabilities["cipher_suites"]["tls13"] == [
            "TLS_AES_128_GCM_SHA256",
            "TLS_AES_256_GCM_SHA384",
            "TLS_CHACHA20_POLY1305_SHA256",
        ]
        source.write_text('{"connect_timeout_ms":1000}')
        first = browser.new_profile(transport=source)
        source.write_text('{"tls":{"max_version":"1.3"}}')
        second = browser.new_profile(transport=source)
        assert first.transport["connect_timeout_ms"] == 1000
        assert first.transport["read_timeout_ms"] == 500
        assert second.transport["tls"]["max_version"] == "1.3"
        assert browser.new_page().profile.transport == browser.transport
        first.transport["read_timeout_ms"] = 1
        assert first.transport["read_timeout_ms"] == 500
        second.transport["tls"]["max_version"] = "1.2"
        assert second.transport["tls"]["max_version"] == "1.3"
        with pytest.raises(NativeError, match="transport.tls.verify"):
            browser.new_profile(transport={"tls": {"verify": False}})
        assert second.transport["read_timeout_ms"] == 500


def test_tls_profile_catalog_is_loaded_per_browser(tmp_path):
    profiles = tmp_path / "tls_profiles.json"
    iana = "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256"
    canonical = "ECDHE-RSA-AES128-GCM-SHA256"
    profiles.write_text(
        json.dumps(
            {
                "schema_version": 1,
                "profiles": {
                    "local_test": {
                        "metadata": {"browser": "Fixture", "version": "1"},
                        "tls": {
                            "grease": False,
                            "curves": ["P-256"],
                            "cipher_suites": {"tls12": [iana, "AES128-SHA"]},
                            "trust_anchors": ["aa", "0011"],
                        },
                    }
                },
            }
        ),
        encoding="utf-8",
    )
    with Browser(tls_profiles_path=profiles) as custom:
        assert custom.transport_capabilities["tls_profiles"] == ["local_test"]
        caps = custom.transport_capabilities
        assert caps["tls12_iana_names"][iana] == canonical
        allowed = set(caps["cipher_suites"]["tls12"])
        assert canonical in allowed and "AES128-SHA" in allowed
        for name in caps["cipher_suites"]["tls12"]:
            selected_suite = custom.new_profile(
                transport={"tls": {"cipher_suites": {"tls12": [name]}}}
            )
            assert selected_suite.transport["tls"]["cipher_suites"]["tls12"] == [name]
        selected = {"tls_profile": "local_test"}
        snapshot = custom.new_profile(transport=selected).transport["tls"]
        assert snapshot["curves"] == ["P-256"]
        assert snapshot["cipher_suites"]["tls12"] == [canonical, "AES128-SHA"]
        assert snapshot["trust_anchors"] == ["aa", "0011"]
        order = list(reversed(caps["cipher_suites"]["tls12"]))
        override = {**selected, "tls": {"cipher_suites": {"tls12": order}}}
        with custom.new_profile(transport=override) as profile:
            assert profile.transport["tls"]["cipher_suites"]["tls12"] == order
        for names, reason in [
            ([iana, canonical], "duplicate"),
            ([canonical + ":ALL"], "unsupported"),
        ]:
            with pytest.raises(NativeError, match=reason):
                custom.new_profile(transport={"tls": {"cipher_suites": {"tls12": names}}})
        assert custom.new_profile(transport=selected).transport["tls"] == snapshot
        with pytest.raises(NativeError, match="unsupported transport.tls_profile"):
            custom.new_profile(transport={"tls_profile": "chrome154"})
    with Browser() as default:
        assert set(default.transport_capabilities["tls_profiles"]) == {
            "chrome145",
            "chrome154",
            "chrome159",
        }

    profiles.write_text(profiles.read_text().replace(iana, "UNKNOWN"), encoding="utf-8")
    with pytest.raises(NativeError, match=r"local_test.*cipher_suites.tls12\[0\].*UNKNOWN"):
        Browser(tls_profiles_path=profiles)
    profiles.write_text('{"schema_version":1,"schema_version":1,"profiles":{}}', encoding="utf-8")
    with pytest.raises(NativeError, match="invalid TLS profiles"):
        Browser(tls_profiles_path=profiles)

    async def concurrent_profiles():
        options = {"proxy": "http://127.0.0.1:1"}
        async with AsyncBrowser(transport=options) as browser:
            options.clear()
            # A local response must not contact the configured, unreachable proxy.
            profiles = await asyncio.gather(
                *(
                    browser.new_profile(
                        transport={"proxy": route}, loader=lambda _: Response(200, b"ok")
                    )
                    for route in (None, browser.transport["proxy"])
                )
            )
            assert [p.transport.get("proxy") for p in profiles] == [None, "http://127.0.0.1:1"]
            pages = await asyncio.gather(*(p.new_page() for p in profiles))
            results = await asyncio.gather(*(p.request("https://fixture.invalid/") for p in pages))
            assert [r.body for r in results] == [b"ok", b"ok"]

    asyncio.run(concurrent_profiles())


def test_transport_preset_switch_and_clear_keep_only_explicit_fields():
    tls = {"min_version": "1.3", "grease": False, "curves": ["P-256"]}
    with Browser(transport={"tls_profile": "chrome145", "tls": tls}) as browser:
        original = browser.transport
        assert original["tls"]["sigalgs"]
        assert "mldsa44" not in original["tls"]["sigalgs"]
        assert original["tls"]["certificate_compression"] == ["brotli"]
        assert original["tls"]["permute_extensions"] is True
        assert original["tls"]["alps_protocols"] == ["h2"]
        assert "trust_anchors" not in original["tls"]
        with browser.new_profile(transport={"tls": {"alpn_protocols": ["http/1.1"]}}) as h1:
            assert "alps_protocols" not in h1.transport["tls"]
            assert "alps_use_new_codepoint" not in h1.transport["tls"]
        with browser.new_profile(transport={"tls_profile": None}) as cleared:
            assert cleared.transport == {"tls": tls}

        custom = {"grease_sigalgs": True, "extension_order": ["supported_groups"]}
        with browser.new_profile(transport={"tls_profile": "chrome154", "tls": custom}) as profile:
            effective = profile.transport["tls"]
            assert effective["sigalgs"] == [
                "mldsa44",
                "mldsa65",
                "mldsa87",
                *original["tls"]["sigalgs"],
            ]
            assert not effective.get("permute_extensions")
            assert effective["trust_anchors"]
            assert effective["grease_sigalgs"] and not effective["grease"]

        reset = {
            "curves": [],
            "sigalgs": [],
            "certificate_compression": [],
            "permute_extensions": None,
        }
        switched = {"tls_profile": "chrome154", "tls": reset}
        with browser.new_profile(transport=switched) as profile:
            snapshot = profile.transport
            assert snapshot["tls_profile"] == "chrome154"
            assert snapshot["tls"]["min_version"] == "1.3"
            assert snapshot["tls"]["grease"] is False
            assert not snapshot["tls"].get("curves")
            assert not snapshot["tls"].get("sigalgs")
            assert not snapshot["tls"].get("grease_sigalgs")
            assert "certificate_compression" not in snapshot["tls"]
            assert "permute_extensions" not in snapshot["tls"]
            with pytest.raises(NativeError, match=r"transport[.]tls[.]permute_extensions"):
                browser.new_profile(transport={"tls": {**custom, "permute_extensions": True}})
            with pytest.raises(NativeError, match=r"transport[.]tls"):
                browser.new_profile(transport={"tls_profile": None, "tls": {"max_version": "1.2"}})
            assert profile.transport == snapshot
        assert browser.new_profile().transport == browser.transport == original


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
