"""Binding events must be passive and remain scoped to the owning page."""

import asyncio
import json
from pathlib import Path
from tempfile import TemporaryDirectory

import pytest

from pyv8c import Browser, Response, TraceConfig
from pyv8c.async_api import Browser as AsyncBrowser


def test_binding_trace_is_passive_and_recovers():
    with Browser(trace=True) as browser:
        page = browser.new_page()
        assert not page.read_trace().events
        assert (
            page.evaluate("""
            const rect = new DOMRect(1,2,3,4);
            let traps = 0;
            const source = new Proxy({}, {get(t,k) {
                ++traps;
                if (k === 'x') return rect.width;
            }});
            rect.x = DOMRect.fromRect(source).x;
            const marker = {toString() { throw 1 }};
            let same;
            try { rect.y = {valueOf() { throw marker }} } catch(e) { same = e === marker }
            [traps, same, rect.x].join()
        """)
            == "4,true,3"
        )
        events = page.read_trace().events
        ctor, width, convert, read, write, failed, last = events
        assert ctor.kind == "construct" and ctor.is_construct
        assert ctor.value == width.receiver == write.receiver == last.receiver
        assert width.depth == 1 and width.value == 3
        assert convert.kind == "method" and convert.arguments == ({"type": "proxy"},)
        assert write.kind == "set" and write.value == read.value == 3
        assert failed.outcome == "throw" and failed.value["type"] == "object"
        assert last.kind == "get" and last.value == 3
        with pytest.raises(TimeoutError):
            page.evaluate("DOMRect.fromRect({get x(){while(true){}}})", timeout=0.1)
        assert page.evaluate("rect.x") == "3"
        assert [e.member for e in page.read_trace().events] == ["x"]
        assert page.evaluate("document.createRange() === undefined") == "true"
        stub = page.read_trace().events[-1]
        assert stub.route == "unimplemented" and stub.outcome == "return"
        assert stub.error is None and stub.value == {"type": "undefined"}
        # A real DOM error must not be converted to a placeholder result.
        assert (
            page.evaluate("try { document.importNode(document) } catch(e) { e.name }")
            == "NotSupportedError"
        )
        failed, name = page.read_trace().events[-2:]
        assert failed.member == "importNode" and failed.outcome == "throw"
        assert failed.error["interface"] == "DOMException" and name.value == "NotSupportedError"
        page.evaluate("document.cookie")
        assert page.read_trace().events[-1].value == {"type": "redacted"}
        # Inline and overflow strings must all survive until the Rust copy.
        page.evaluate("""
            const params = new URLSearchParams();
            params.append('k'.repeat(160), 'v'.repeat(240), 'last')
        """)
        append = page.read_trace().events[-1]
        assert append.arguments == ("k" * 160, "v" * 240, "last")


def test_trace_report_groups_actual_routes_without_consuming(capfd):
    seen = []
    with Browser(trace=TraceConfig(callback=seen.append, buffer_size=7)) as browser:
        page = browser.new_page()
        page.evaluate(
            """
            try { AudioContext() } catch {}
            for (let i = 0; i < 2; i++) new AudioContext();
            document.requestStorageAccess().then(value => globalThis.fulfilled = value === undefined);
            try { new DOMRect().x = {valueOf(){ throw null }} } catch {}
            navigator.language
        """,
            filename="test.js",
        )
        report = page.trace_report(limit=None)
        assert (report.total, report.dropped, report.group_count) == (7, 2, 6)
        assert (report.unimplemented, report.exceptions, report.probes) == (3, 2, 0)
        warnings = capfd.readouterr().err
        assert warnings.count("AudioContext.constructor") == 1
        assert warnings.count("Document.requestStorageAccess.method") == 1
        top = page.trace_report(limit=1)
        assert top.groups == report.groups[:1] and top.total == 7 and top.group_count == 6
        assert top.groups[0].count == 2 and top.groups[0].sample.sequence == 2
        assert page.trace_report(limit=0).groups == () and not seen
        assert page.profile.web_api_overrides.diagnostics() == {
            "AudioContext.constructor": 2,
            "Document.requestStorageAccess.method": 1,
        }
        batch = page.read_trace()
        assert tuple(seen) == batch.events
        assert [g.sample for g in report.groups] == [seen[i] for i in (1, 0, 3, 4, 5, 6)]
        assert seen[0].route == "illegal_constructor" and not seen[0].is_construct
        assert seen[1].outcome == "return" and seen[1].value == seen[1].receiver
        assert seen[4].route == "unimplemented_promise" and seen[4].value == {"type": "promise"}
        assert page.evaluate("fulfilled") == "true"
        assert seen[-1].error is None and seen[-1].outcome == "throw"
        assert page.trace_report().total == 0

        filtered = browser.new_page(trace=TraceConfig(routes="unimplemented"))
        filtered.evaluate("try { AudioContext() } catch {} new AudioContext()")
        assert [e.is_construct for e in filtered.read_trace().events] == [True]


def test_trace_filters_drop_counts_and_close():
    with TemporaryDirectory(dir=Path.cwd()) as directory:
        _check_output(Path(directory) / "output.jsonl")


def _check_output(path):
    seen = []
    config = TraceConfig(
        events="get",
        routes=["fixed_override", "python_override"],
        max_string_length=3,
        buffer_size=1,
        output=path,
        callback=seen.append,
    )
    with Browser(trace=config) as browser:
        profile = browser.new_profile()
        profile.web_api_overrides.configure({"Navigator.vendor": "local"})
        profile.web_api_overrides.getter("Document", "title", lambda: "test")
        page = profile.new_page()
        quiet = profile.new_page(trace=False)
        assert quiet.evaluate("navigator.vendor") == "local"
        assert not quiet.read_trace().events
        assert page.evaluate("document.title + navigator.vendor") == "testlocal"
        assert not seen
        batch = page.read_trace()
        assert batch.dropped == 1 and tuple(seen) == batch.events
        assert seen[0].value == "tes" and seen[0].truncated
        page.trace = False
        assert not page.trace
        page.evaluate("navigator.vendor")
        page.trace = True
        page.evaluate("navigator.vendor")
    assert [e.sequence for e in seen] == [1, 3]
    assert [e["sequence"] for e in map(json.loads, path.read_text().splitlines())] == [1, 2, 3]


def test_async_trace_origin_and_navigation():
    def loader(req):
        if req.url.endswith("/app.js"):
            return Response(302, headers=(("location", b"/bundle.js?v=1"),))
        if req.url.endswith("/bundle.js?v=1"):
            return Response(
                200,
                b"""function read(){return document.title}
                Promise.resolve().then(read);
                window.addEventListener('load',read);
            """,
            )
        return Response(
            200, b"<title>ok</title><script>document.title</script><script src='/app.js'></script>"
        )

    async def run():
        async with AsyncBrowser() as browser:
            profile = await browser.new_profile(
                loader=loader,
                trace=TraceConfig(
                    scripts=["*/bundle.js?v=*", "local-?.js"], interfaces="Document", events="get"
                ),
            )
            page = await profile.new_page()
            for generation in (2, 3):
                await page.goto("https://fixture.invalid/start")
                assert await page.evaluate("read()", filename="other.js") == "ok"
                await page.evaluate("document.title", filename="local-a.js")
                await page.set_trace(False)
                await page.evaluate("read()")
                await page.set_trace(True)
                report = await page.trace_report()
                assert [group.count for group in report.groups] == [3, 1]
                batch = await page.flush_trace()
                assert [g.sample for g in report.groups] == [batch.events[0], batch.events[-1]]
                assert [e.script for e in batch.events] == [
                    "https://fixture.invalid/bundle.js?v=1"
                ] * 3 + ["local-a.js"]
                assert all(e.generation == generation and e.value == "ok" for e in batch.events)
                current = batch.events[0]
                if generation == 2:
                    first = current
                else:
                    assert current.page_id == first.page_id and current.realm_id != first.realm_id

    asyncio.run(run())


def test_trace_callback_reentry_and_cancelled_reader():
    seen = []

    def observe(event):
        seen.append(event)
        if len(seen) == 1:
            sibling.close()
            raise ValueError("observer failure")

    with Browser(trace=TraceConfig(interfaces="Navigator", callback=observe)) as browser:
        page = browser.new_page()
        sibling = browser.new_page()
        sibling.evaluate("navigator.language")
        page.evaluate("navigator.language; navigator.userAgent")
        batch = page.read_trace()
        assert len(batch.events) == 2 and len(seen) == 3
        assert seen[0].page_id != seen[1].page_id
        assert page.evaluate("1+1") == "2"

    async def cancel():
        delivered = asyncio.Event()
        async with AsyncBrowser() as browser:
            page = await browser.new_page(
                trace=TraceConfig(interfaces="Navigator", callback=lambda event: delivered.set())
            )
            await page.evaluate("navigator.language")
            pending = asyncio.create_task(page.read_trace())
            await asyncio.sleep(0)
            pending.cancel()
            with pytest.raises(asyncio.CancelledError):
                await pending
            await asyncio.wait_for(delivered.wait(), 2)
            assert not (await page.read_trace()).events

    asyncio.run(cancel())


def test_deep_probes_are_passive_and_separate_from_bindings():
    with Browser(trace=TraceConfig(mode="deep")) as browser:
        page = browser.new_page()
        assert not page.read_trace().events
        assert (
            page.evaluate("""
            const r = new DOMRect(2);
            ['x' in r, 'absent' in r, !!Object.getOwnPropertyDescriptor(r, 'x'),
             !!Object.getOwnPropertyDescriptor(r, 'absent')].join()
        """)
            == "true,false,false,false"
        )
        probes = [e for e in page.read_trace().events if e.interface == "DOMRect"]
        ctor, *queries = probes
        assert ctor.kind == "construct"
        assert [(e.kind, e.member, e.value) for e in queries] == [
            ("has", "x", True),
            ("has", "absent", False),
            ("descriptor", "x", False),
            ("descriptor", "absent", False),
        ]
        assert all(
            e.route == "property" and e.outcome == "probe" and e.receiver == ctor.value
            for e in queries
        )
        assert (
            page.evaluate("""
            let reads = 0, writes = 0, traps = 0;
            const marker = {};
            Object.defineProperty(r, 'a', {
                get(){ ++reads; throw marker }, set(v){ ++writes }
            });
            Object.defineProperty(r, 7, {get(){ return ++reads }});
            const q = new DOMRect();
            Object.setPrototypeOf(q, new Proxy({}, {has(){++traps;return true}}));
            let same;
            try { r.a } catch(e){ same = e === marker }
            r.a = 1;
            [same, 'a' in r, !!Object.getOwnPropertyDescriptor(r, 7), r[7],
             'viaProxy' in q, reads, writes, traps].join()
        """)
            == "true,true,true,2,true,2,1,1"
        )
        report = page.trace_report()
        events = page.read_trace().events
        assert report.probes == sum(e.outcome == "probe" for e in events)
        assert not any(e.kind in ("get", "set") and e.member in ("a", "7") for e in events)
        assert [e.value for e in events if e.member == "viaProxy"] == [{"type": "unknown"}]
        assert (
            page.evaluate("""
            Object.defineProperty(r, 'extra', {value: 4, configurable:true, writable:true});
            r.extra = 5;
            r[42] = undefined;
            window.tmp = 8;
            [r.extra, r[42], 42 in r, Object.getOwnPropertyDescriptor(r, 'extra').value,
             delete r.extra, 'extra' in r, tmp].join()
        """)
            == "5,,true,5,true,false,8"
        )
        events = page.read_trace().events
        assert all(e.outcome == "probe" for e in events if e.route == "property")
        assert [(e.kind, e.value) for e in events if e.member == "extra" and e.kind != "set"] == [
            ("descriptor", False),
            ("define", 4),
            ("get", 5),
            ("descriptor", True),
            ("delete", {"type": "unknown"}),
            ("has", False),
        ]
        assert any(e.kind == "set" and e.member == "extra" and e.value == 5 for e in events)
        assert any(
            e.kind == "get" and e.member == "42" and e.value == {"type": "undefined"}
            for e in events
        )
        assert any(e.kind == "get" and e.member == "tmp" and e.value == 8 for e in events)
        assert (
            page.evaluate("""
            const typed = new Uint8Array();
            Object.setPrototypeOf(typed, {5:true});
            Object.setPrototypeOf(q, typed);
            5 in q
        """)
            == "false"
        )
        assert [e.value for e in page.read_trace().events if e.member == "5"] == [
            {"type": "unknown"}
        ]
        assert page.evaluate("r.x=9; r.x") == "9"
        assert [e.route for e in page.read_trace().events] == ["rust_value", "rust_value"]


def test_deep_mode_is_per_page_and_survives_navigation():
    config = TraceConfig(
        mode="deep",
        enabled=False,
        interfaces="DOMRect",
        routes="property",
        events=("has", "descriptor"),
        scripts="*.js",
        buffer_size=2,
    )
    script = """(() => {
        const r = new DOMRect();
        return ['x' in r, !!Object.getOwnPropertyDescriptor(r,'x'),
                'missing' in r, 'y' in r, 'width' in r, 'language' in navigator].join()
    })()"""
    with Browser(trace=config) as browser:
        profile = browser.new_profile(loader=lambda _: Response(200, b"<!doctype html>"))
        page = profile.new_page()
        ordinary = profile.new_page(trace=TraceConfig())
        assert ordinary.evaluate(script, filename="a.js") == "true,false,false,true,true,true"
        assert not any(e.route == "property" for e in ordinary.read_trace().events)
        assert ordinary.evaluate("Reflect.preventExtensions(new DOMRect())") == "true"
        page.evaluate(script, filename="a.js")
        page.trace = True
        page.evaluate(script, filename="other")
        assert not page.read_trace().events
        for generation in (1, 2):
            assert page.evaluate(script, filename="a.js") == "true,false,false,true,true,true"
            batch = page.read_trace()
            assert batch.dropped == 3
            assert [(e.kind, e.value) for e in batch.events] == [
                ("has", True),
                ("descriptor", False),
            ]
            assert all(
                e.generation == generation
                and e.interface == "DOMRect"
                and e.script == "a.js"
                and e.kind in ("has", "descriptor")
                for e in batch.events
            )
            if generation == 1:
                first = batch.events[0]
                page.goto("https://fixture.invalid/second")
            else:
                assert first.realm_id != batch.events[0].realm_id
        page.trace = False
        page.evaluate(script, filename="a.js")
        assert not page.read_trace().events
