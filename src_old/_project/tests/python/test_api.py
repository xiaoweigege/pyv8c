import asyncio
import concurrent.futures
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

import pytest

from pyv8c import Browser, NativeError


class OuterApi(unittest.TestCase):
    def test_node_is_same_node_uses_generated_rust_route(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            result = page.evaluate("""(() => {
                const first = document.createElement('div');
                const second = document.createElement('div');
                return JSON.stringify([
                    first.isSameNode(first), first.isSameNode(second),
                    first.isSameNode(null), Node.prototype.isSameNode.length
                ]);
            })()""")
            self.assertEqual(result, "[true,false,false,1]")

    def test_node_get_root_node_uses_generated_rust_route(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            result = page.evaluate("""(() => {
                const attached = document.createElement('div');
                document.body.appendChild(attached);
                const detached = document.createElement('span');
                return JSON.stringify([
                    attached.getRootNode() === document,
                    detached.getRootNode() === detached,
                    detached.getRootNode(null) === detached,
                    (() => {
                        let reads = 0;
                        const marker = {};
                        try { attached.getRootNode({get composed() { ++reads; throw marker; }}); }
                        catch (e) { return reads === 1 && e === marker; }
                    })(),
                    (() => { try { detached.getRootNode(1); } catch (e) { return e.name; } })(),
                    Node.prototype.getRootNode.length
                ]);
            })()""")
            self.assertEqual(result, '[true,true,true,true,"TypeError",0]')

    def test_native_objects_and_atomic_token_updates(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            result = page.evaluate("""(() => {
                const f = document.body.appendChild(document.createElement('iframe'));
                const w = f.contentWindow, impl = w.document.implementation;
                const doc = DOMImplementation.prototype.createHTMLDocument.call(impl, ' a   b ');
                const el = w.document.createElement('div'), list = el.classList;
                document.adoptNode(el);
                const observer = new MutationObserver(() => {});
                observer.observe(el, {attributeFilter: new Set(['class'])});
                el.id = 'ignored';
                list.add('a', 'b', 'a', 'c');
                let error;
                try { list.remove('a', 'bad token') } catch (e) { error = e.name }
                const records = observer.takeRecords();
                return JSON.stringify([impl === w.document.implementation,
                    impl instanceof w.DOMImplementation, Object.hasOwn(impl, 'createHTMLDocument'),
                    doc instanceof w.Document, doc.defaultView, doc.title, el.classList === list,
                    list instanceof w.DOMTokenList, [...list], error, records.length,
                    list.replace('a', 'c'), el.className]);
            })()""")
            self.assertEqual(
                json.loads(result),
                [
                    True,
                    True,
                    False,
                    True,
                    None,
                    "a b",
                    True,
                    True,
                    ["a", "b", "c"],
                    "InvalidCharacterError",
                    1,
                    True,
                    "c b",
                ],
            )

    def test_live_collections_keep_identity_across_adoption(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            result = page.evaluate("""(() => {
                const frame = document.body.appendChild(document.createElement('iframe'));
                const w = frame.contentWindow, root = w.document.createElement('div');
                const nodes = root.childNodes, elements = root.children;
                const text = root.appendChild(document.createTextNode('text'));
                const el = root.appendChild(document.createElement('span'));
                el.id = 'entry';
                const initial = nodes.length === 2 && nodes[0] === text && elements.length === 1
                    && elements.entry === el && HTMLCollection.prototype.item.call(elements, 0) === el;
                document.adoptNode(root);
                frame.remove();
                root.removeChild(text);
                el.id = 'next';
                return initial && nodes === root.childNodes && elements === root.children
                    && nodes instanceof w.NodeList && elements instanceof w.HTMLCollection
                    && nodes.length === 1 && [...nodes][0] === el && elements.entry === undefined
                    && elements.namedItem('next') === el && nodes.item(1) === null;
            })()""")
            self.assertEqual(result, "true")

    def test_dispatcher_returns_ordered_snapshots_in_receiver_realm(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            result = page.evaluate("""(() => {
                const w = document.body.appendChild(document.createElement('iframe')).contentWindow;
                const el = w.document.createElement('div');
                const names = () => Element.prototype.getAttributeNames.call(el);
                el.setAttribute('Z', ''); el.id = 'id'; el.title = 'first';
                const snapshot = names();
                el.setAttribute('Z', '2'); el.removeAttribute('id'); el.id = 'next';
                return JSON.stringify([Object.getPrototypeOf(snapshot) === w.Array.prototype,
                    snapshot, names(), names() !== names()]);
            })()""")
            self.assertEqual(
                json.loads(result), [True, ["z", "id", "title"], ["z", "title", "id"], True]
            )

    def test_dispatcher_converts_multiple_numbers_in_order(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            result = page.evaluate(r"""(() => {
                const t = document.createTextNode('A\ud83d\ude00BC');
                const frame = document.body.appendChild(document.createElement('iframe'));
                const w = frame.contentWindow;
                const child = w.document.createTextNode('test');
                const seen = [];
                const value = t.substringData(
                    {valueOf() { seen.push(t.substringData(0, 1)); return 3; }},
                    {valueOf() { seen.push('count'); return -1; }}
                );
                const error = fn => { try { fn(); } catch (e) { return e.name; } };
                return JSON.stringify([w.CharacterData.prototype.substringData.call(t, 3, 1),
                    t.substringData.call(child, 1, 2), error(() => t.substringData.call(frame, 0, 1)),
                    value, seen, t.substringData(3, "-1"), t.substringData(1, 1).charCodeAt(0),
                    t.substringData(4294967299, 1), t.substringData(5, 1),
                    error(() => t.substringData(-1, 1)), error(() => t.substringData(1)),
                    error(() => t.substringData({valueOf() { throw RangeError(); }},
                        {valueOf() { seen.push('unexpected'); return 0; }}))]);
            })()""")
            self.assertEqual(
                json.loads(result),
                [
                    "B",
                    "es",
                    "TypeError",
                    "BC",
                    ["A", "count"],
                    "BC",
                    0xD83D,
                    "B",
                    "",
                    "IndexSizeError",
                    "TypeError",
                    "RangeError",
                ],
            )

    def test_dispatcher_tree_order_and_optional_force(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            self.assertEqual(
                page.evaluate("""
                    const parentNode = document.createElement('div');
                    const a = parentNode.appendChild(document.createElement('span'));
                    const b = parentNode.appendChild(document.createElement('span'));
                    const observer = new MutationObserver(records => globalThis.count = records.length);
                    observer.observe(a, {attributes:true});
                    const before = a.compareDocumentPosition(b);
                    parentNode.appendChild(a);
                    const same = a.isEqualNode(b);
                    const added = a.toggleAttribute('data-x');
                    a.toggleAttribute('data-x', true);
                    const changed = !a.isEqualNode(b);
                    const removed = !a.toggleAttribute('data-x', undefined);
                    a.toggleAttribute('data-x', false);
                    [before, a.compareDocumentPosition(b), parentNode.childElementCount,
                     parentNode.firstElementChild === b, a.previousElementSibling === b,
                     same, added, changed, removed, a.hasAttributes()].join()
                """),
                "4,2,2,true,true,true,true,true,true,false",
            )
            self.assertEqual(page.evaluate("String(globalThis.count)"), "2")

    def test_constructor_first_access_from_another_realm(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            probe = """(() => {
                const w = document.body.appendChild(document.createElement('iframe')).contentWindow;
                const keys = Reflect.ownKeys(w);
                const parent = w.HTMLElement;
                w.HTMLElement = null;
                const d = Object.getOwnPropertyDescriptor(w, 'HTMLButtonElement');
                const C = d.value;
                const proto = C.prototype;
                proto.local = 1;
                const ok = C === w.HTMLButtonElement && C !== HTMLButtonElement &&
                    C instanceof w.Function && !(C instanceof Function) &&
                    Object.getPrototypeOf(C) === parent &&
                    Object.getPrototypeOf(proto) === parent.prototype && proto.constructor === C &&
                    !('local' in HTMLButtonElement.prototype) &&
                    d.writable && !d.enumerable && d.configurable &&
                    Reflect.ownKeys(w).every((key, i) => key === keys[i]);
                w.AbortController = 42;
                return ok && w.AbortController === 42 && delete w.DOMParser && !('DOMParser' in w);
            })()"""
            self.assertEqual(page.evaluate(probe), "true")
            page.replace_document()
            self.assertEqual(page.evaluate(probe), "true")

    def test_environment_inheritance(self):
        from pyv8c.async_api import Browser as AsyncBrowser

        async def check(path):
            async with AsyncBrowser(environment=path) as browser:
                profile = await browser.new_profile(environment={"locale": {"language": "de"}})
                self.assertEqual(browser.environment["locale"]["language"], "fr")
                self.assertEqual(profile.environment["locale"]["languages"], ["de"])
                page = await profile.new_page()
                self.assertEqual(await page.evaluate("navigator.language"), "de")

        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "environment.json"
            path.write_text('{"locale":{"language":"fr"}}', encoding="utf8")
            with Browser(environment={"screen": {"width": 1600}}) as browser:
                profile = browser.new_profile(environment=str(path))
                self.assertEqual(profile.environment["screen"]["width"], 1600)
                self.assertEqual(profile.environment["locale"]["languages"], ["fr"])
                self.assertEqual(browser.new_profile().environment, browser.environment)
            asyncio.run(check(path))

    def test_profile_environment_across_realms(self):
        with Browser() as browser:
            defaults = browser.new_profile()
            patch = {
                "locale": {"languages": ["fr-CA", "fr"]},
                "screen": {"width": 1920},
                "viewport": {"width": 925},
                "device": {"hardware_concurrency": 6},
            }
            profile = browser.new_profile(environment=patch)
            patch["locale"]["languages"].clear()
            profile.environment["screen"].clear()
            self.assertEqual(profile.environment["screen"]["width"], 1920)
            page = profile.new_page()
            probe = """(() => {
                const child = document.body.appendChild(document.createElement('iframe')).contentWindow;
                const a = navigator.languages;
                return [navigator.language, a.join('|'), a === navigator.languages, Object.isFrozen(a),
                        a !== child.navigator.languages, child.navigator.languages instanceof child.Array,
                        child.navigator.language, navigator.hardwareConcurrency, screen.width,
                        child.screen.width, innerWidth, child.innerWidth, child.innerHeight].join();
            })()"""
            expected = "fr-CA,fr-CA|fr,true,true,true,true,fr-CA,6,1920,1920,925,300,150"
            self.assertEqual(page.evaluate(probe), expected)
            self.assertEqual(
                page.evaluate("innerWidth=71; screen.width=1; [innerWidth,screen.width].join()"),
                "71,1920",
            )
            page.goto("about:blank")
            self.assertEqual(page.evaluate(probe), expected)
            self.assertEqual(
                defaults.new_page().evaluate("navigator.language"),
                browser.environment["locale"]["language"],
            )
            for invalid in (
                {"bindings": {}},
                {"viewport": {"width": -1}},
                {"locale": {"languages": []}},
            ):
                with self.assertRaises(NativeError):
                    browser.new_profile(environment=invalid)

    def test_concurrent_chromium_versions(self):
        from contextlib import ExitStack

        root = Path(__file__).resolve().parents[2]
        versions = ("145.0.7632.162", "154.0.8030.0")

        def open_browser(version):
            return Browser(
                idl_path=root / f"idls/{version}.zip", environment=root / f"envs/{version}.json"
            )

        def observe(page):
            page.goto("about:blank")
            return page.evaluate("""(() => {
                const f = document.body.appendChild(document.createElement('iframe'));
                const child = f.contentWindow;
                return [typeof FeaturePolicy, typeof PermissionsPolicy,
                        typeof child.FeaturePolicy, typeof child.PermissionsPolicy,
                        child.parent === window, child.Document !== Document,
                        document.title, child.document.title].join();
            })()""")

        with ExitStack() as stack, concurrent.futures.ThreadPoolExecutor(2) as pool:
            browsers = [stack.enter_context(b) for b in pool.map(open_browser, versions)]
            pages = []
            for browser, version in zip(browsers, versions, strict=True):
                self.assertEqual(browser.idl_version, version)
                major = version.split(".")[0]
                self.assertIn(f"Chrome/{major}.", browser.environment["navigator"]["user_agent"])
                profile = browser.new_profile()
                profile.web_api_overrides.getter("Document", "title", lambda value=major: value)
                pages.append(profile.new_page())
            expected = [
                "function,undefined,function,undefined,true,true,145,145",
                "undefined,function,undefined,function,true,true,154,154",
            ]
            self.assertEqual(list(pool.map(observe, pages)), expected)
            with Browser(
                idl_path=root / f"idls/{versions[0]}.zip",
                environment=root / f"envs/{versions[1]}.json",
            ) as mixed:
                self.assertEqual(mixed.idl_version, versions[0])
            browsers[0].close()
            self.assertEqual(observe(pages[1]), expected[1])

    def test_browser_binding_snapshot_and_isolation(self):
        root = Path(__file__).resolve().parents[2]
        version = (root / "idls/default.txt").read_text().strip()
        source = json.loads((root / f"envs/{version}.json").read_bytes())
        with tempfile.TemporaryDirectory() as directory:
            archive = Path(directory) / "definitions.zip"
            archive.write_bytes((root / f"idls/{version}.zip").read_bytes())
            env = Path(directory) / "环境.json"
            env.write_text(json.dumps(source), encoding="utf8")
            with Browser(idl_path=archive, environment=str(env)) as first:
                self.assertEqual(first.idl_version, version)
                original = first.environment
                original.clear()
                self.assertEqual(first.environment, source)
                source["locale"]["language"] = "fr"
                source["locale"]["languages"] = ["fr"]
                env.write_text(json.dumps(source), encoding="utf8")
                from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

                with ZipFile(archive) as original_zip:
                    entries = [(i, original_zip.read(i)) for i in original_zip.infolist()[:2]]
                    exposure = json.loads(original_zip.read("exposure.json"))
                window = next(r for r in exposure["bindings"]["realms"] if r["name"] == "Window")
                window["interfaces"]["Navigator"]["prototype"].reverse()
                with ZipFile(archive, "w") as updated:
                    for info, value in entries:
                        updated.writestr(info, value)
                    updated.writestr(
                        ZipInfo("exposure.json"), json.dumps(exposure), compress_type=ZIP_DEFLATED
                    )
                with Browser(idl_path=archive, environment=env) as second:
                    self.assertEqual(second.environment["locale"]["language"], "fr")
                    archive.write_bytes(b"invalid")
                    with self.assertRaises(NativeError):
                        Browser(idl_path=archive)
                    with self.assertRaises(NativeError):
                        Browser(environment={"bindings": {}})
                    a, b = first.new_profile(), second.new_profile()
                    a.web_api_overrides.getter("Document", "title", lambda: "first")
                    b.web_api_overrides.getter("Document", "title", lambda: "second")
                    left, right = a.new_page(), b.new_page()
                    keys = "Object.getOwnPropertyNames(Navigator.prototype)"
                    self.assertEqual(
                        left.evaluate(keys + ".join()"), right.evaluate(keys + ".reverse().join()")
                    )
                    probe = """(() => {
                        const f = document.body.appendChild(document.createElement('iframe'));
                        return [document.title, f.contentDocument.title,
                                f.contentWindow.Navigator !== Navigator].join();
                    })()"""
                    with concurrent.futures.ThreadPoolExecutor(2) as pool:
                        results = list(pool.map(lambda page: page.evaluate(probe), [left, right]))
                    self.assertEqual(results, ["first,first,true", "second,second,true"])
                left.replace_document()
                self.assertEqual(left.evaluate("document.title"), "first")
                self.assertEqual(a.new_page().evaluate("document.title"), "first")

    def test_lifecycle_dom_and_generation(self):
        with Browser() as browser:
            profile = browser.new_profile()
            a, b = profile.new_page(), profile.new_page()
            self.assertEqual(
                a.evaluate(
                    "globalThis.node=document.createElement('div'); node.id='x'; document.body.appendChild(node); document.getElementById('x')===node"
                ),
                "true",
            )
            self.assertEqual(b.evaluate("typeof node"), "undefined")
            self.assertEqual(a.evaluate("window"), "[object Window]")
            self.assertEqual(
                a.evaluate(
                    "const original = Navigator; window.Navigator = null;"
                    "navigator.marker = 1; navigator instanceof original && "
                    "navigator === clientInformation && navigator.clipboard === navigator.clipboard && "
                    "navigator.permissions instanceof Permissions && screen.orientation instanceof ScreenOrientation && "
                    "history instanceof History && document.location === location && "
                    "document.implementation.createHTMLDocument().location === null"
                ),
                "true",
            )
            self.assertEqual(b.evaluate("typeof navigator.marker"), "undefined")
            identity = (
                "window === self && top === window && parent === window && frames === window"
                " && frames.length === 0 && opener === null && frameElement === null && !closed"
                " && document.defaultView === window"
            )
            self.assertEqual(a.evaluate(identity), "true")
            self.assertEqual(
                a.evaluate(
                    "self = 42; parent = 1; frames = 2; length = 3; opener = 4;"
                    "self === 42 && parent === 1 && frames === 2 && length === 3 && opener === 4"
                    " && !Reflect.set(window, 'top', 5) && top === window"
                ),
                "true",
            )
            self.assertEqual(b.evaluate(identity), "true")
            self.assertEqual(a.replace_document(), 2)
            self.assertEqual(a.evaluate("typeof navigator.marker"), "undefined")
            self.assertEqual(a.evaluate(identity), "true")
            self.assertEqual(a.evaluate("typeof node+':'+document.body.id"), "undefined:")
            a.close()
            a.close()
            with self.assertRaises(NativeError):
                a.evaluate("1")
            self.assertEqual(b.evaluate("2+3"), "5")
            profile.close()
            with self.assertRaises(NativeError):
                b.evaluate("1")
        browser.close()

    def test_frame_identity_and_navigation(self):
        with Browser() as browser:
            profile = browser.new_profile()
            with self.assertRaisesRegex(NativeError, "duplicate IDL member"):
                profile._web_api_overrides(
                    "configure", '{"Navigator.language":"en","Navigator.language":"fr"}'
                )
            with self.assertRaisesRegex(NativeError, "unsupported IDL value"):
                profile.web_api_overrides.configure(
                    {"Navigator.language": "en", "Navigator.languages": [1]}
                )
            with self.assertRaisesRegex(NativeError, "protected"):
                profile.web_api_overrides.configure(
                    {"Document.title": "staged", "Window.navigator": "invalid"}
                )
            profile.web_api_overrides.configure({"Navigator.language": "zh-CN"})
            page = profile.new_page()
            self.assertEqual(
                page.evaluate("""
                    const root = document.createElement('div');
                    const frame = root.appendChild(document.createElement('iframe'));
                    if (frame.contentWindow !== null || frame.contentDocument !== null) throw Error();
                    document.body.appendChild(root);
                    const child = frame.contentWindow, oldDoc = frame.contentDocument;
                    const nested = oldDoc.body.appendChild(oldDoc.createElement('iframe'));
                    const inner = nested.contentWindow;
                    const view = Object.getOwnPropertyDescriptor(Document.prototype, 'defaultView');
                    frame.src = 'about:blank';
                    frame instanceof HTMLIFrameElement && child === frames[0] && length === 1 &&
                    child.frameElement === frame && child.parent === window && child.top === window &&
                    inner === child.frames[0] && inner.parent === child && inner.top === window &&
                    oldDoc === child.document && oldDoc instanceof child.Document &&
                    !(oldDoc instanceof Document) && child.Array !== Array &&
                    view.get.call(oldDoc) === child && child.navigator.language === 'zh-CN' &&
                    Document.prototype.createElement.call(oldDoc,'div') instanceof child.HTMLDivElement
                """),
                "true",
            )
            self.assertEqual(
                page.evaluate("""
                    const current = frame.contentDocument;
                    const committed = current !== oldDoc && current.defaultView === child &&
                        oldDoc.defaultView === null && frame.contentWindow === child &&
                        child.document === current && child.length === 0 && inner.closed;
                    frame.setAttribute('src','about:blank');
                    root.remove();
                    const detached = length === 0 && frame.contentDocument === null &&
                        frame.contentWindow === null && child.closed && child.parent === null &&
                        child.frameElement === null && current.defaultView === null;
                    document.body.appendChild(root);
                    const fresh = frame.contentDocument;
                    committed && detached && frames[0] !== child && fresh !== current
                """),
                "true",
            )
            self.assertEqual(page.evaluate("fresh === frame.contentDocument"), "true")
            page.replace_document()
            self.assertEqual(page.evaluate("length === 0 && frames[0] === undefined"), "true")
            # The first listener replaces a sibling before its original start action runs.
            self.assertEqual(
                page.evaluate("""
                    (() => {
                        const box = document.createElement('div');
                        const a = box.appendChild(document.createElement('iframe'));
                        const b = box.appendChild(document.createElement('iframe'));
                        let calls = 0;
                        a.onload = () => { b.remove(); box.appendChild(b); };
                        b.onload = () => ++calls;
                        document.body.appendChild(box);
                        const result = [calls, frames.length, b.contentWindow === frames[1]].join();
                        box.remove();
                        return result;
                    })()
                """),
                "1,2,true",
            )

    def test_nested_event_dispatch_and_microtask_checkpoint(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            fixture = Path(__file__).parents[1] / "fixtures" / "execution_fixture.js"
            page.evaluate(fixture.read_text(encoding="utf-8"))
            self.assertEqual(
                json.loads(page.evaluate("JSON.stringify(executionEvidence.webApi)")),
                ["rtl", "RTL", True, True, False, False, False, True, True, ""] + ["TypeError"] * 3,
            )
            self.assertEqual(page.evaluate("executionEvidence.observers.join()"), "1,true")
            self.assertEqual(
                json.loads(page.evaluate("JSON.stringify(executionEvidence.comments)")),
                [
                    True,
                    True,
                    True,
                    "#comment",
                    8,
                    4,
                    "\U0001f600",
                    "a\U0001f600b",
                    "",
                    0,
                    True,
                    "",
                    "null",
                    "",
                    0,
                    True,
                    True,
                    "foreign",
                    True,
                    "TypeError",
                    "TypeError",
                ],
            )
            self.assertEqual(
                json.loads(page.evaluate("JSON.stringify(executionEvidence.conversions)")),
                [False, "convert", True, "bubbles", "cancelable", True, False, False],
            )
            self.assertEqual(
                json.loads(page.evaluate("JSON.stringify(executionEvidence.nodes)")),
                [True] * 8 + ["TypeError"] * 6 + [True, True],
            )
            expected = [True] * 15 + ["TypeError"] * 5
            self.assertEqual(
                json.loads(page.evaluate("JSON.stringify(executionEvidence.receivers)")),
                [expected, expected, True],
            )
            self.assertEqual(
                page.evaluate("executionEvidence.dispatch.join()"),
                "capture:1,outer,true,InvalidStateError,inner,true,true,true,bubble:3,"
                "false,true,true,0,returned,before.promise,queued,inner.promise,after,nested.promise",
            )
            self.assertEqual(
                page.evaluate("""
                    const saved = new Event('load');
                    window.addEventListener('load', () => { throw Error('listener'); });
                    window.addEventListener('load', e => trace.push(e.target === window));
                    window.dispatchEvent(saved) && trace.pop() && saved.target === window
                """),
                "true",
            )

    def test_timer_lifetime_and_order(self):
        with Browser() as browser:
            profile = browser.new_profile()
            signal = threading.Event()
            profile.web_api_overrides.method("Document", "hasFocus", signal.set)
            page = profile.new_page()
            fixture = Path(__file__).parents[1] / "fixtures" / "execution_fixture.js"
            page.evaluate(fixture.read_text(encoding="utf-8"))
            deadline = time.monotonic() + 5
            while page.evaluate("!!executionEvidence.clock") != "true":
                self.assertLess(time.monotonic(), deadline)
                time.sleep(0.005)
            self.assertEqual(
                page.evaluate("executionEvidence.ticks.join()"),
                "first,true,promise,microtask,second,child",
            )
            self.assertEqual(
                page.evaluate("executionEvidence.clock.join()"), "true,true,true,true,true,2"
            )
            page.evaluate("setTimeout(() => document.hasFocus(), 250)")
            page.replace_document()
            self.assertFalse(signal.wait(0.35))
            page.evaluate("setTimeout(() => document.hasFocus(), 15)")
            self.assertTrue(signal.wait(3))
            signal.clear()
            page.evaluate("setInterval(() => document.hasFocus(), 200)")
            page.close()
            self.assertFalse(signal.wait(0.3))

    def test_errors_budget_and_recovery(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            for code in ("let = ;", "throw Error('expected')"):
                with self.assertRaises(NativeError):
                    page.evaluate(code)
            self.assertEqual(
                page.evaluate(
                    "globalThis.queueOrder=[]; Promise.resolve().then(()=>queueOrder.push('p')); queueMicrotask(()=>queueOrder.push('q')); 'ok'"
                ),
                "ok",
            )
            self.assertEqual(page.evaluate("queueOrder.join(',')"), "p,q")
            with self.assertRaises(NativeError):
                page.evaluate("queueMicrotask(null)")
            for code in (
                "while(true){}",
                "Promise.resolve().then(function spin(){Promise.resolve().then(spin)})",
            ):
                with self.assertRaises(TimeoutError):
                    page.evaluate(code, timeout=0.04)
                self.assertEqual(page.evaluate("42"), "42")
            page.evaluate("""
                globalThis.interrupted = new Event('interrupt', {cancelable:true});
                addEventListener('interrupt', e => { e.preventDefault(); while(true){} }, {once:true});
            """)
            with self.assertRaises(TimeoutError):
                page.evaluate("dispatchEvent(interrupted)", timeout=0.04)
            self.assertEqual(
                page.evaluate(
                    "interrupted.eventPhase === 0 && interrupted.currentTarget === null && !dispatchEvent(interrupted)"
                ),
                "true",
            )
            for timeout in (0, -1, float("nan"), float("inf")):
                with self.assertRaises(ValueError):
                    page.evaluate("1", timeout)
            with self.assertRaises(ValueError):
                page.evaluate("1\0throw Error('hidden')")

    def test_profile_idl_routes_and_lifetime(self):
        import gc
        import weakref

        with Browser() as browser:
            profile = browser.new_profile()
            idl = profile.web_api_overrides
            with self.assertRaises(NativeError):
                idl.configure({"Navigator.language": "en", "Navigator.hardwareConcurrency": -1})
            with self.assertRaisesRegex(NativeError, "protected"):
                idl.configure({"Document.title": "staged", "Window.navigator": "invalid"})
            idl.configure({"Navigator.language": "es", "Navigator.languages": ["es", "en"]})
            with self.assertRaises(NativeError):
                idl.method("Document", "createElement", lambda: None)
            with self.assertRaises(NativeError):
                idl.getter("Window", "navigator", lambda: None)
            calls = []

            @idl.getter("Document", "title")
            def title():
                return "custom"

            ref = weakref.ref(title)
            del title
            idl.setter("Document", "title", calls.append)
            idl.method("CSS", "escape", lambda value: value.upper())
            idl.method("Navigator", "getBattery", lambda: 1 / 0)
            page = profile.new_page()
            with self.assertRaises(NativeError):
                idl.configure({"Navigator.vendor": "late"})
            self.assertEqual(
                page.evaluate(
                    "document.title='set'; [navigator.language, Object.isFrozen(navigator.languages),"
                    "navigator.languages===navigator.languages,document.title,CSS.escape('ok')].join()"
                ),
                "es,true,true,custom,OK",
            )
            self.assertEqual(calls, ["set"])
            page.evaluate(
                "navigator.getBattery().catch(e=>globalThis.failed=e.message.includes('ZeroDivisionError'));"
                "for (let i=0;i<2;i++) try{ navigator.productSub }catch{}"
                "try{new Document()}catch{}"
            )
            self.assertEqual(page.evaluate("failed"), "true")
            self.assertEqual(
                idl.diagnostics(reset=True),
                {"Navigator.productSub.getter": 2, "Document.constructor": 1},
            )
            self.assertEqual(idl.diagnostics(), {})
            page.replace_document()
            self.assertEqual(page.evaluate("navigator.language + document.title"), "escustom")
            sibling = profile.new_page()
            self.assertEqual(sibling.evaluate("navigator.language + document.title"), "escustom")
            sibling.evaluate("document.title='sibling'")
            self.assertEqual(calls, ["set", "sibling"])
            other = browser.new_profile().new_page()
            self.assertEqual(
                other.evaluate("navigator.language"),
                browser.environment["locale"]["language"],
            )
            self.assertEqual(other.evaluate("document.title"), "")
            profile.close()
            gc.collect()
            self.assertIsNone(ref())

    def test_routes_web_api_overrides_and_reentry(self):
        with Browser() as browser:
            profile = browser.new_profile()
            calls = []

            def extension(value):
                calls.append(value)
                with self.assertRaises(RuntimeError):
                    page.evaluate("1")
                return {"value": value, "text": "中文"}

            profile.web_api_overrides.method("Document", "execCommand", extension)
            profile.web_api_overrides.method("Document", "hasFocus", lambda: 1 / 0)
            with self.assertRaisesRegex(NativeError, "unknown or protected method"):
                profile.web_api_overrides.method("Document", "createElement", lambda _: None)
            with self.assertRaisesRegex(NativeError, "duplicate"):
                profile.web_api_overrides.method("Document", "execCommand", lambda _: None)
            page = profile.new_page()
            self.assertEqual(page.evaluate("document.body.nodeType"), "1")
            self.assertEqual(page.evaluate("document.execCommand.length"), "1")
            self.assertEqual(
                json.loads(page.evaluate("JSON.stringify(document.execCommand(7))")),
                {"value": 7, "text": "中文"},
            )
            self.assertEqual(calls, [7])
            with self.assertRaises(NativeError):
                page.evaluate("navigator.productSub")
            with self.assertRaises(NativeError):
                page.evaluate("document.hasFocus()")
            self.assertEqual(
                page.evaluate("try{navigator.productSub}catch(e){e.name}"), "NotSupportedError"
            )
            self.assertEqual(
                page.evaluate(
                    "try{document.hasFocus()}catch(e){e.message.includes('ZeroDivisionError')}"
                ),
                "true",
            )
            with self.assertRaises(NativeError):
                profile.web_api_overrides.method("Document", "hasFocus", lambda: True)

    def test_cancel_and_close_active_repeat_five(self):
        for _ in range(5):
            browser = Browser()
            entered = threading.Event()
            profile = browser.new_profile()
            profile.web_api_overrides.method("Document", "hasFocus", entered.set)
            page = profile.new_page()
            operation = page.submit("document.hasFocus(); while(true){}", timeout=3)
            self.assertTrue(entered.wait(2))
            operation.cancel()
            with self.assertRaises(NativeError):
                operation.result(timeout=2)
            self.assertEqual(page.evaluate("'recovered'"), "recovered")
            entered.clear()
            operation = page.submit("document.hasFocus(); while(true){}", timeout=3)
            self.assertTrue(entered.wait(2))
            # A queued structural submission must not hold Python's close lock.
            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                queued = pool.submit(page.evaluate, "'must not succeed'")
                closed = pool.submit(browser.close)
                closed.result(timeout=3)
                with self.assertRaises(NativeError):
                    queued.result(timeout=2)
            with self.assertRaises(NativeError):
                operation.result(timeout=2)

    def test_async_and_independent_browsers(self):
        async def exercise():
            from pyv8c import async_api

            async with async_api.Browser() as first, async_api.Browser() as second:
                entered = threading.Event()
                profile = await first.new_profile()
                profile.web_api_overrides.method("Document", "hasFocus", entered.set)
                pages = [await profile.new_page(), await second.new_page()]
                self.assertEqual(
                    await asyncio.gather(*(p.evaluate("40+2") for p in pages)), ["42", "42"]
                )
                task = asyncio.create_task(
                    pages[0].evaluate("document.hasFocus(); while(true){}", timeout=3)
                )
                self.assertTrue(await asyncio.to_thread(entered.wait, 2))
                task.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await task
                self.assertEqual(await pages[0].evaluate("7"), "7")
                self.assertEqual(await pages[1].evaluate("9"), "9")

        asyncio.run(exercise())

    def test_concurrent_callers_and_completed_waiter_identity(self):
        with Browser() as browser:
            profile = browser.new_profile()
            pages = [profile.new_page() for _ in range(4)]

            def exercise(index):
                page = pages[index]
                return [page.evaluate(f"{index}*100+{step}") for step in range(20)]

            with concurrent.futures.ThreadPoolExecutor(4) as pool:
                values = list(pool.map(exercise, range(4)))
            self.assertEqual(values, [[str(i * 100 + j) for j in range(20)] for i in range(4)])
            operation = pages[0].submit("'same result'")
            self.assertEqual(operation.result(), "same result")
            self.assertEqual(operation.result(), "same result")
            operation.cancel()  # Late cancel cannot affect the next operation.
            self.assertEqual(pages[1].evaluate("8"), "8")

    def test_concurrent_page_creation_and_close(self):
        for close_browser in (False, True):
            with Browser() as browser, concurrent.futures.ThreadPoolExecutor(8) as pool:
                profile = browser.new_profile()
                sibling = browser.new_profile().new_page()
                existing = profile.new_page()
                gate = threading.Barrier(8)

                def create():
                    gate.wait(timeout=5)
                    try:
                        return profile.new_page()
                    except NativeError as error:
                        self.assertEqual(error.status, 4)
                        return None

                pending = [pool.submit(create) for _ in range(7)]
                gate.wait(timeout=5)
                (browser if close_browser else profile).close()
                for page in [existing, *(f.result(timeout=5) for f in pending)]:
                    if page is not None:
                        with self.assertRaises(NativeError) as failure:
                            page.evaluate("1")
                        self.assertEqual(failure.exception.status, 4)
                if not close_browser:
                    self.assertEqual(sibling.evaluate("1+1"), "2")

    def test_implicit_close_releases_callback_while_idle(self):
        import gc
        import weakref

        released = threading.Event()
        browser = Browser()
        profile = browser.new_profile()

        def title():
            return "alive"

        finalizer = weakref.finalize(title, released.set)
        profile.web_api_overrides.getter("Document", "title", title)
        page = profile.new_page()
        self.assertEqual(page.evaluate("document.title"), "alive")
        del title, page, profile, browser
        gc.collect()
        self.assertTrue(released.wait(5))
        self.assertFalse(finalizer.alive)

    def test_interpreter_exit_closes_unclosed_browser(self):
        code = "from pyv8c import Browser; b=Browser(); p=b.new_profile().new_page(); op=p.submit('while(true){}', timeout=None); print('started', flush=True)"
        result = subprocess.run(
            [sys.executable, "-c", code],
            capture_output=True,
            text=True,
            timeout=10,
            env=os.environ.copy(),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("started", result.stdout)

    def test_independent_import_has_no_old_framework(self):
        import pyv8c
        from pyv8c import _pyv8c
        from pyv8c.web_api_overrides import WebAPIOverrides

        self.assertIs(Browser, _pyv8c.Browser)
        self.assertIs(pyv8c.WebAPIOverrides, WebAPIOverrides)
        self.assertEqual(Browser.__module__, "pyv8c._pyv8c")
        package = Path(pyv8c.__file__).resolve().parent
        self.assertEqual(Path(_pyv8c.__file__).resolve(), package / "_pyv8c.pyd")
        self.assertTrue(package.is_relative_to(Path(sys.prefix).resolve()))
        self.assertIsNone(importlib.util.find_spec("pyv8c_runtime"))
        for name in (
            "pyv8c.pyv8",
            "pyv8c.web",
            "pyv8c._native",
            "pyv8c.platform",
            "pyv8c.extensions",
        ):
            self.assertIsNone(importlib.util.find_spec(name))
        with Browser() as browser:
            profile = browser.new_profile()
            self.assertIsInstance(profile.web_api_overrides, WebAPIOverrides)
            self.assertFalse(hasattr(profile, "extensions"))
        self.assertFalse(
            any(name.split(".")[0] in {"legacy", "_pyv8", "pyv8c_runtime"} for name in sys.modules)
        )


if __name__ == "__main__":
    unittest.main()


def test_async_close_waits_for_active_creates_and_rejects_new_ones(monkeypatch):
    from pyv8c import async_api

    async def exercise_profile_close():
        browser = async_api.Browser()
        profile = await browser.new_profile()
        entered = asyncio.Event()
        release = asyncio.Event()
        close_started = asyncio.Event()
        original_create = async_api._create
        original_close_when_idle = profile._close_when_idle

        async def delayed_create(factory, **kwargs):
            if factory == profile._native.new_page:
                entered.set()
                await release.wait()
            return await original_create(factory, **kwargs)

        async def observe_close(close_native):
            close_started.set()
            await original_close_when_idle(close_native)

        monkeypatch.setattr(async_api, "_create", delayed_create)
        monkeypatch.setattr(profile, "_close_when_idle", observe_close)
        creating = asyncio.create_task(profile.new_page())
        await entered.wait()
        closing = asyncio.create_task(profile.close())
        await close_started.wait()
        assert not closing.done()
        with pytest.raises(RuntimeError, match="closing or closed"):
            await profile.new_page()
        release.set()
        page = await creating
        await closing
        with pytest.raises(RuntimeError, match="closing or closed"):
            await profile.new_page()
        await page.close()
        await browser.close()

    async def exercise_browser_close():
        browser = async_api.Browser()
        entered = asyncio.Event()
        release = asyncio.Event()
        close_started = asyncio.Event()
        original_create = async_api._create
        native_new_profile = browser._native.new_profile
        original_close_when_idle = browser._close_when_idle

        async def delayed_create(factory, **kwargs):
            if factory == native_new_profile:
                entered.set()
                await release.wait()
            return await original_create(factory, **kwargs)

        async def observe_close(close_native):
            close_started.set()
            await original_close_when_idle(close_native)

        monkeypatch.setattr(async_api, "_create", delayed_create)
        monkeypatch.setattr(browser, "_close_when_idle", observe_close)
        creating = asyncio.create_task(browser.new_profile())
        await entered.wait()
        closing = asyncio.create_task(browser.close())
        await close_started.wait()
        assert not closing.done()
        with pytest.raises(RuntimeError, match="closing or closed"):
            await browser.new_profile()
        release.set()
        await creating
        await closing

    async def exercise_browser_new_page_close_race():
        browser = async_api.Browser()
        entered = asyncio.Event()
        release = asyncio.Event()
        close_started = asyncio.Event()
        original_create = async_api._create
        original_close_when_idle = browser._close_when_idle

        async def delayed_create(factory, **kwargs):
            if browser._default is not None and factory == browser._default._native.new_page:
                entered.set()
                await release.wait()
            return await original_create(factory, **kwargs)

        async def observe_close(close_native):
            close_started.set()
            await original_close_when_idle(close_native)

        monkeypatch.setattr(async_api, "_create", delayed_create)
        monkeypatch.setattr(browser, "_close_when_idle", observe_close)
        creating = asyncio.create_task(browser.new_page())
        await entered.wait()
        closing = asyncio.create_task(browser.close())
        await close_started.wait()
        release.set()
        page = await creating
        await closing
        assert page.profile.browser is browser

    async def exercise_shared_close_waiter():
        browser = async_api.Browser()
        close_started = asyncio.Event()
        original_close_when_idle = browser._close_when_idle

        async def observe_close(close_native):
            close_started.set()
            await original_close_when_idle(close_native)

        monkeypatch.setattr(browser, "_close_when_idle", observe_close)
        cancelled_waiter = asyncio.create_task(browser.close())
        await close_started.wait()
        remaining_waiter = asyncio.create_task(browser.close())
        cancelled_waiter.cancel()
        with pytest.raises(asyncio.CancelledError):
            await cancelled_waiter
        await remaining_waiter
        await browser.close()

    async def main():
        await exercise_profile_close()
        await exercise_browser_close()
        await exercise_browser_new_page_close_race()
        await exercise_shared_close_waiter()

    async_api.run(main())


def test_public_api_modes():
    from pyv8c import async_api, sync_api

    with sync_api.Browser() as browser:
        page = browser.new_page()
        assert browser.new_page().profile is page.profile
        page.profile.close()
        assert browser.new_page().profile is not page.profile
        from pyv8c import Response

        page = browser.new_profile(loader=lambda _: Response(200, b"ok")).new_page()
        assert page.request("https://fixture.invalid/").body == b"ok"
        page.goto("about:blank")
        assert page.evaluate("40 + 2") == "42"

    async def visit():
        async with async_api.Browser() as browser:
            async with await browser.new_profile(loader=lambda _: Response(200, b"ok")) as profile:
                page = await profile.new_page()
                assert (await page.request("https://fixture.invalid/")).body == b"ok"
                await page.goto("about:blank")
                assert page.profile.browser is browser
                assert await page.evaluate("40 + 2") == "42"
                await page.close()
            first, second = await asyncio.gather(browser.new_page(), browser.new_page())
            assert second.profile is first.profile
            await first.profile.close()
            assert (await browser.new_page()).profile is not first.profile

    async_api.run(visit())
