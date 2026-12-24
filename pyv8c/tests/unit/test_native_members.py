"""Members answered in C++ without the GIL (pyv8/src/interfaces/native_members.cpp).

Each native variant answers only the cases it can prove the Python callback would
answer the same way, so every test here holds the two side by side: what the page
sees through the native path, and what the Python implementation says for the same
input.  The ``*_do_not_enter_python`` tests are what the variants are for.
"""
import random
import sys
from urllib.parse import urlsplit

import pytest


def require_pyv8():
    return pytest.importorskip("pyv8c.pyv8", reason="native pyv8 extension is not importable")


def offline_loader(url, request):
    kind = "text/javascript" if urlsplit(str(url)).path.endswith(".js") else "text/html"
    return {"status": 200, "url": str(url), "body": "", "headers": {"content-type": kind}}


@pytest.fixture
async def page():
    require_pyv8()
    from pyv8c.async_api import Browser

    browser = await Browser(resource_loader=offline_loader, stub_logging="off", cache=False,
                            gpu_enabled=False).__aenter__()
    try:
        page = browser.new_profile().new_page()
        await page.goto("https://native.test/", wait_until="domcontentloaded", timeout=10)
        yield page
    finally:
        await browser.close()


def _python_base64(member, text):
    """What the Python callback answers: the value, or the error's DOM name."""
    from pyv8c.web.bom.utils import base64_like

    try:
        return base64_like("Window", member, text)
    except Exception as error:  # noqa: BLE001 - the error's name is the answer
        name = error.get_name() if hasattr(error, "get_name") else type(error).__name__
        return "!" + name


_JS_BASE64 = """((member, inputs) => inputs.map(text => {
    try { return self[member](text); } catch (e) { return '!' + e.name; }
}))"""


def _base64_cases():
    rng = random.Random(7)
    cases = ["", "aGk=", "aGk", "aGk==", "YQ", "YR==", "YQ===", "a", "ab=c", " a G k = ",
             "\taGVs\nbG8=\x0c", "aGVsbG8gd29ybGQ", "@@@@", "aGk=é", "ÿþ",
             "Zm9vYmFy", "Zm9vYmE=", "Zm9vYg==", "=", "==", "A===", "AA=A"]
    alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/= \t\n-_*"
    for _ in range(300):
        cases.append("".join(rng.choice(alphabet) for _ in range(rng.randrange(0, 24))))
    for _ in range(100):
        cases.append("".join(chr(rng.randrange(0, 256)) for _ in range(rng.randrange(0, 40))))
    return cases


@pytest.mark.parametrize("member", ["atob", "btoa"])
async def test_base64_answers_what_the_python_callback_answers(page, member):
    cases = _base64_cases()
    seen = page.evaluate(f"({_JS_BASE64})({member!r}, {cases!r})")
    expected = [_python_base64(member, text) for text in cases]
    assert seen == expected


@pytest.mark.parametrize("expression, expected", [
    ("atob()", "!TypeError"),
    ("btoa('\\u0100')", "!InvalidCharacterError"),
    ("atob(12)", "×"),
    ("atob(null)", "\u009eée"),
    ("atob({toString() { return 'aGk='; }})", "hi"),
    ("btoa(undefined)", "dW5kZWZpbmVk"),
    ("atob(Symbol())", "!TypeError"),
])
async def test_base64_arguments_that_need_converting_still_convert(page, expression, expected):
    assert page.evaluate(f"(() => {{ try {{ return {expression}; }} catch (e) {{ return '!' + e.name; }} }})()") \
        == expected


async def test_text_encoder_answers_what_the_python_callback_answers(page):
    texts = ["", "plain", "é中\U0001f600", "lone \ud800 surrogate", "\udc00x\ud83d",
             "a" * 1000, "\x00\x7f\x80"]
    seen = page.evaluate(
        f"(texts => texts.map(t => Array.from(new TextEncoder().encode(t))))({texts!r})")
    assert seen == [list(text.encode("utf-16", "surrogatepass").decode("utf-16", "replace")
                         .encode("utf-8")) for text in texts]
    assert page.evaluate("""(() => {
        const e = new TextEncoder();
        const a = e.encode(), b = e.encode(undefined), c = e.encode(12), d = e.encode(null);
        return [a instanceof Uint8Array, a.length, b.length, Array.from(c), Array.from(d),
                Object.getPrototypeOf(a) === Uint8Array.prototype];
    })()""") == [True, 0, 0, [49, 50], [110, 117, 108, 108], True]


async def test_same_object_members_are_the_same_object(page):
    assert page.evaluate("""(() => [
        performance === performance, self.performance === window.performance,
        crypto === crypto, crypto.subtle === crypto.subtle,
        performance.now() >= 0, typeof crypto.subtle.digest,
    ])()""") == [True, True, True, True, True, "function"]


async def test_another_realm_reads_a_same_object_member_through_python(page):
    """A frame's own object, never this realm's, and the getter still runs its checks."""
    assert page.evaluate("""(() => {
        const frame = document.createElement('iframe');
        document.body.appendChild(frame);
        const child = frame.contentWindow;
        const get = Object.getOwnPropertyDescriptor(window, 'performance')?.get
            || Object.getOwnPropertyDescriptor(Window.prototype, 'performance').get;
        return [child.performance !== performance, child.performance === child.performance,
                get.call(child) === child.performance];
    })()""") == [True, True, True]


@pytest.mark.parametrize("script, names", [
    ("for (let i = 0; i < 300; i++) self.__x = atob(btoa('page ' + i));", ("fn_atob", "fn_btoa")),
    ("const e = new TextEncoder(); for (let i = 0; i < 300; i++) self.__x = e.encode('t' + i);",
     ("fn_encode",)),
    ("for (let i = 0; i < 300; i++) self.__x = [performance, crypto, crypto.subtle];",
     ("get_performance", "get_crypto", "get_subtle")),
])
async def test_plain_calls_do_not_enter_python(page, script, names):
    page.evaluate("[performance, crypto, crypto.subtle]")  # the first read is Python's
    calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in names:
            calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate(f"(() => {{ {script} }})()")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert calls == []


def _clock(page):
    from pyv8c.foundation.clock import clock_of

    return clock_of(page.window._services)


async def test_now_reads_the_clock_python_reads(page):
    """Interleaved with Python's own readings it never runs backwards, and sits on the grid."""
    clock = _clock(page)
    page.evaluate("performance.now()")  # the first call hands the clock over
    readings = []
    for _ in range(50):
        readings.append(clock.now_ms())
        readings.append(page.evaluate("performance.now()"))
    readings.append(clock.now_ms())
    assert readings == sorted(readings)
    # The readings are multiples of 2^-23 ms (Chromium subtracts two double
    # millisecond times of the monotonic clock), so they sit near the 0.1 grid.
    assert all(abs(value / 0.1 - round(value / 0.1)) < 1e-6 for value in readings)


async def test_now_follows_a_reset_and_a_new_resolution(page):
    clock = _clock(page)
    page.evaluate("performance.now()")
    clock.resolution_ms = 0.005
    try:
        fine = page.evaluate("Array.from({length: 200}, () => performance.now())")
        assert any(abs(value / 0.1 - round(value / 0.1)) > 1e-6 for value in fine)
        assert all(abs(value / 0.005 - round(value / 0.005)) < 2e-5 for value in fine)
    finally:
        clock.resolution_ms = 0.1
    before = page.evaluate("performance.now()")
    clock.reset()
    after = page.evaluate("performance.now()")
    assert after < before and after < 50


async def test_now_does_not_enter_python(page):
    page.evaluate("performance.now()")
    calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in ("fn_now", "now_ms"):
            calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate("(() => { for (let i = 0; i < 300; i++) self.__t = performance.now(); })()")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert calls == []


async def test_computed_size_does_not_enter_python(page):
    await page.set_content(
        '<div id="box" style="width:80px;height:20px;color:red"></div>',
        wait_until="domcontentloaded")
    assert page.evaluate("""(() => {
        const view = getComputedStyle(document.getElementById('box'));
        globalThis.__sizeView = view;
        return [view.width, view.height, view.inlineSize, view.blockSize];
    })()""") == ["80px", "20px", "80px", "20px"]
    calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in (
                "__v8_name_get__", "_named", "_value", "read", "_native_computed_cell"):
            calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate("""(() => {
            const view = __sizeView;
            for (let i = 0; i < 300; i++) {
                self.__t = view.width;
                self.__t = view.height;
                self.__t = view.inlineSize;
                self.__t = view.blockSize;
            }
        })()""")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert calls == []

    color_calls = []

    def color_profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in (
                "__v8_name_get__", "_named", "_value", "read"):
            color_calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, color_profiler)
    try:
        page.evaluate("__sizeView.color")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert color_calls


async def test_getComputedStyle_loop_does_not_enter_python_after_first_layout(page):
    await page.set_content(
        '<div id="a" style="width:10px"></div><div id="b" style="width:20px"></div>',
        wait_until="domcontentloaded")
    assert page.evaluate("""(() => {
        globalThis.__nodes = [...document.querySelectorAll('div')];
        return __nodes.map(n => getComputedStyle(n).width);
    })()""") == ["10px", "20px"]
    calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in (
                "fn_getComputedStyle", "computed_style_object", "__v8_name_get__",
                "_named", "_value", "read", "_native_computed_cell", "_facade_for_native"):
            calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate("""(() => {
            const nodes = __nodes;
            for (let i = 0; i < 80; i++)
                for (const n of nodes) self.__t = getComputedStyle(n).width;
        })()""")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert calls == []


async def test_getComputedStyle_returns_a_fresh_declaration(page):
    await page.set_content('<div id="box" style="width:40px"></div>',
                           wait_until="domcontentloaded")
    assert page.evaluate("""(() => {
        const el = document.getElementById('box');
        getComputedStyle(el).width;
        const a = getComputedStyle(el);
        const b = getComputedStyle(el);
        return [a !== b, a instanceof CSSStyleDeclaration, b instanceof CSSStyleDeclaration,
                a.width, b.width];
    })()""") == [True, True, True, "40px", "40px"]


async def test_native_computed_style_color_still_enters_python(page):
    await page.set_content(
        '<div id="box" style="width:40px;color:red"></div>',
        wait_until="domcontentloaded")
    page.evaluate("""(() => {
        const el = document.getElementById('box');
        getComputedStyle(el).width;
        globalThis.__el = el;
    })()""")
    color_calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in (
                "__v8_name_get__", "_named", "_value", "read", "_facade_for_native"):
            color_calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        color = page.evaluate("getComputedStyle(__el).color")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert color
    assert color_calls


async def test_documentElement_keep_does_not_enter_python(page):
    page.evaluate("document.documentElement")
    calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in ("get_documentElement",):
            calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate("""(() => {
            for (let i = 0; i < 300; i++) self.__t = document.documentElement;
        })()""")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert calls == []


async def test_documentElement_keep_invalidates_on_root_replace(page):
    assert page.evaluate("""(() => {
        const old = document.documentElement;
        const next = document.createElement('html');
        document.replaceChild(next, old);
        return document.documentElement === next;
    })()""") is True


async def test_client_rect_does_not_enter_python_after_first_layout(page):
    await page.set_content(
        '<div id="box" style="width:80px;height:20px"></div>',
        wait_until="domcontentloaded")
    assert page.evaluate("""(() => {
        const el = document.getElementById('box');
        getComputedStyle(el).width;
        const first = el.getBoundingClientRect();
        globalThis.__el = el;
        return [first.width, first.height, first instanceof DOMRect];
    })()""") == [80, 20, True]
    calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in (
                "fn_getBoundingClientRect", "_client_rect", "layout_snapshot",
                "get_x", "get_y", "get_width", "get_height", "get_top", "get_right",
                "get_bottom", "get_left", "_facade_for_native"):
            calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate("""(() => {
            for (let i = 0; i < 80; i++) {
                const r = __el.getBoundingClientRect();
                self.__t = r.x + r.y + r.width + r.height + r.top + r.right + r.bottom + r.left;
            }
        })()""")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert calls == []


async def test_a_worker_answers_natively_what_python_would(page):
    """The same members on a worker's global: same values, same objects."""
    script = """
        const e = new TextEncoder();
        postMessage([atob('aGk='), btoa('hi'), Array.from(e.encode('\\u00e9')),
                     performance === self.performance, crypto.subtle === crypto.subtle,
                     typeof performance.now(), performance.now() >= 0]);
    """
    page.evaluate(f"""(() => {{
        const url = URL.createObjectURL(new Blob([{script!r}], {{type: 'text/javascript'}}));
        const worker = new Worker(url);
        worker.onmessage = event => {{ window.__answer = event.data; }};
    }})()""")
    await page.wait_for("window.__answer !== undefined", timeout=10)
    assert page.evaluate("window.__answer") == ["hi", "aGk=", [195, 169], True, True, "number", True]


async def test_digest_answers_what_hashlib_answers(page):
    """Every length around each block boundary, for all four, as hex."""
    import hashlib

    lengths = sorted(set(range(140)) | {183, 191, 192, 255, 256, 257, 1000})
    page.evaluate(f"""(() => {{
        window.__digests = null;
        const names = ['SHA-1', 'SHA-256', 'SHA-384', 'SHA-512'];
        const lengths = {lengths!r};
        const hex = b => Array.from(new Uint8Array(b), x => x.toString(16).padStart(2, '0')).join('');
        const jobs = [];
        for (const name of names) for (const n of lengths) {{
            const data = new Uint8Array(n).map((_, i) => (i * 31 + n) & 255);
            jobs.push(crypto.subtle.digest(name, data).then(hex));
        }}
        Promise.all(jobs).then(all => {{ window.__digests = all; }});
    }})()""")
    await page.wait_for("window.__digests !== null", timeout=10)
    digests = page.evaluate("window.__digests")
    expected = [hashlib.new(name, bytes((i * 31 + n) & 255 for i in range(n))).hexdigest()
                for name in ("sha1", "sha256", "sha384", "sha512") for n in lengths]
    assert digests == expected


async def test_digest_takes_every_form_the_python_callback_takes(page):
    page.evaluate("""(() => {
        window.__forms = null;
        const bytes = new Uint8Array([1, 2, 3, 4, 5, 6]);
        const hex = b => Array.from(new Uint8Array(b), x => x.toString(16).padStart(2, '0')).join('');
        const named = Object.create({name: 'SHA-256'});
        const getter = {get name() { return 'SHA-256'; }};
        // A synchronous throw and a rejection both count: the answer is the error's name.
        const settle = run => {
            let promise;
            try { promise = run(); } catch (e) { return Promise.resolve(['!' + e.name]); }
            return promise.then(b => [b instanceof ArrayBuffer, hex(b)], e => ['!' + e.name]);
        };
        Promise.all([
            settle(() => crypto.subtle.digest('sha-256', bytes)),
            settle(() => crypto.subtle.digest({name: 'Sha-256'}, bytes.buffer)),
            settle(() => crypto.subtle.digest('SHA-256', new DataView(bytes.buffer, 2, 3))),
            settle(() => crypto.subtle.digest('SHA-256', bytes.subarray(2, 5))),
            settle(() => crypto.subtle.digest(named, bytes)),
            settle(() => crypto.subtle.digest(getter, bytes)),
            settle(() => crypto.subtle.digest('MD5', bytes)),
            settle(() => crypto.subtle.digest('SHA-256', 'text')),
            // Only a cross-origin-isolated page has SharedArrayBuffer at all.
            typeof SharedArrayBuffer === 'undefined' ? Promise.resolve(['!TypeError'])
                : settle(() => crypto.subtle.digest('SHA-256', new Uint8Array(new SharedArrayBuffer(4)))),
        ]).then(all => { window.__forms = all; });
    })()""")
    await page.wait_for("window.__forms !== null", timeout=10)
    import hashlib

    full = hashlib.sha256(bytes([1, 2, 3, 4, 5, 6])).hexdigest()
    part = hashlib.sha256(bytes([3, 4, 5])).hexdigest()
    forms = page.evaluate("window.__forms")
    assert forms[:6] == [[True, full], [True, full], [True, part], [True, part], [True, full],
                         [True, full]]
    assert forms[6] == ["!NotSupportedError"]
    assert forms[7] == ["!TypeError"]
    assert forms[8] == ["!TypeError"]


async def test_sample_rate_is_kept_and_still_right(page):
    assert page.evaluate("""(() => {
        const live = new OfflineAudioContext(1, 128, 22050);
        const rates = [];
        for (let i = 0; i < 5; i++) rates.push(live.sampleRate);
        return rates.concat([new OfflineAudioContext(1, 128, 44100).sampleRate]);
    })()""") == [22050, 22050, 22050, 22050, 22050, 44100]


@pytest.mark.parametrize("prepare, script, names", [
    ("window.__ctx = new OfflineAudioContext(1, 128, 44100); __ctx.sampleRate;",
     "for (let i = 0; i < 300; i++) self.__x = __ctx.sampleRate;", ("get_sampleRate",)),
    ("", "for (let i = 0; i < 300; i++) crypto.subtle.digest('SHA-256', new Uint8Array([i]));",
     ("fn_digest",)),
])
async def test_kept_and_hashed_members_do_not_enter_python(page, prepare, script, names):
    page.evaluate(f"(() => {{ {prepare} }})()" if prepare else "0")
    calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name in names:
            calls.append(frame.f_code.co_name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate(f"(() => {{ {script} }})()")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert calls == []


async def test_same_origin_frames_reach_each_other_without_the_python_check(page):
    """Equal security tokens: V8 lets same-origin realms through on its own, while a
    cross-origin frame is still asked about, and still refused."""
    page.evaluate("""(() => {
        window.__same = document.body.appendChild(document.createElement('iframe'));
        const other = document.createElement('iframe');
        other.src = 'https://other.test/';
        window.__other = document.body.appendChild(other);
    })()""")
    await page.wait_for("__other.contentDocument === null", timeout=10)
    calls = []

    def profiler(frame, event, arg):
        if event == "call" and frame.f_code.co_name == "__v8_cross_origin_check__":
            calls.append(1)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate("""(() => {
            for (let i = 0; i < 300; i++) self.__d = __same.contentWindow.document.URL;
        })()""")
        same = len(calls)
        refused = page.evaluate(
            "(() => { try { __other.contentWindow.document; return 'read'; } catch (e) { return e.name; } })()")
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert same == 0
    assert refused == "SecurityError"
    assert len(calls) > 0


def _message_calls(frame, event):
    if event == "call" and frame.f_code.co_name in (
            "fn_postMessage", "_post_message", "post_to_parent", "structured_clone"):
        return frame.f_code.co_name
    return None


async def test_plain_post_message_does_not_enter_python(page):
    page.evaluate("""
        window.received = null;
        window.same = false;
        onmessage = (event) => {
            const first = event.data;
            window.same = first === event.data;
            window.received = [first.a, first.b[0], first.b[1] === null, first.b[2],
                               event.origin, event.source === window,
                               event.ports.length, event.isTrusted];
        };
    """)
    calls = []

    def profiler(frame, event, arg):
        name = _message_calls(frame, event)
        if name is not None:
            calls.append(name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate('postMessage({a:1, b:[true, null, "x"]}, "*")')
        await page.run_until_idle(timeout=2)
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert calls == []
    assert page.evaluate("same") is True
    assert page.evaluate("received") == [1, True, True, "x", "https://native.test", True, 0, True]


async def test_post_message_with_a_host_object_stays_on_python(page):
    page.evaluate(
        "window.received = null; onmessage = (event) => {"
        " window.received = event.data.blob instanceof Blob && event.data.blob.size; }")
    calls = []

    def profiler(frame, event, arg):
        name = _message_calls(frame, event)
        if name is not None:
            calls.append(name)

    page.realm.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate('postMessage({blob: new Blob(["hi"])}, "*")')
        await page.run_until_idle(timeout=2)
        refused = page.evaluate(
            '(() => { try { postMessage(1, "*", null); return "allowed"; } '
            'catch (e) { return e.name; } })()')
    finally:
        page.realm.executor.call(sys.setprofile, None)
    assert "fn_postMessage" in calls
    assert page.evaluate("received") == 2
    assert refused == "TypeError"
    assert page.evaluate(
        '(() => { try { postMessage(() => 1); return "allowed"; } '
        'catch (e) { return e.name; } })()') == "DataCloneError"


async def test_worker_plain_post_message_does_not_enter_python(page):
    page.evaluate("""
        window.result = null;
        window.worker = new Worker(URL.createObjectURL(new Blob([
            'onmessage = (event) => postMessage({echo: event.data, n: 1})'
        ], {type: 'text/javascript'})));
        worker.onmessage = (event) => { window.result = event.data; };
    """)
    await page.run_until_idle(timeout=2)
    worker = next(iter(page._owned.workers))
    calls = []

    def profiler(frame, event, arg):
        name = _message_calls(frame, event)
        if name is not None:
            calls.append(name)

    worker._runtime.executor.call(sys.setprofile, profiler)
    try:
        page.evaluate("worker.postMessage('z')")
        await page.wait_for("window.result !== null", timeout=2)
    finally:
        worker._runtime.executor.call(sys.setprofile, None)
    assert calls == []
    assert page.evaluate("result") == {"echo": "z", "n": 1}
