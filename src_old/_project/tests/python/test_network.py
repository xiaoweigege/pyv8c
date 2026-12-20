import asyncio
import gc
import json
import os
import subprocess
import sys
import threading
import time
import unittest
import weakref
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from pyv8c import (
    Browser,
    NativeError,
    Request,
    Response,
)


class Echo(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.send_response(201)
        self.send_header("X-Test", "one")
        self.send_header("X-Test", "two")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class EnvironmentHandler(Echo):
    def do_GET(self):
        with self.server.lock:
            self.server.observed.append(
                (
                    self.path,
                    self.headers.get_all("User-Agent"),
                    self.headers.get_all("Accept-Language"),
                )
            )
        name = self.path.rsplit("/", 1)[-1]
        self.send_response(302 if name == "start" else 200)
        if name == "start":
            self.send_header("Location", "index")
        self.send_header("Content-Type", "text/javascript" if name == "app.js" else "text/html")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if name == "index":
            self.wfile.write(b'<body><script src="app.js"></script><iframe src="child"></iframe>')
        elif name == "app.js":
            self.wfile.write(b"window.loadedLanguage = navigator.language")


class FetchHandler(Echo):
    def do_GET(self):
        if self.path == "/slow":
            self.server.started.set()
            self.server.release.wait(8)
            try:
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b"late")
            except ConnectionError:
                pass
            finally:
                self.server.finished.set()
            return
        if self.path == "/disconnect":
            self.close_connection = True
            return
        if self.path == "/notify":
            self.server.notified.set()
        self.send_response(404 if self.path == "/missing" else 200)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.end_headers()
        self.wfile.write(b'{"ok":true}' if self.path == "/json" else b"fetch-body")


ENV_PROBE = """JSON.stringify([loadedLanguage, ...[window, frames[0]].map(w =>
    [w.navigator.userAgent, w.navigator.languages, w.screen.width, w.innerWidth])])"""


class Network(unittest.TestCase):
    def test_window_fetch_response_text_and_relative_url(self):
        with ThreadingHTTPServer(("127.0.0.1", 0), FetchHandler) as server, Browser() as browser:
            worker = threading.Thread(target=server.serve_forever, args=(0.02,))
            worker.start()
            try:
                page = browser.new_profile().new_page()
                base = f"http://127.0.0.1:{server.server_port}"
                page.goto(base + "/dir/page")
                page.evaluate("""
                    globalThis.fetchResult = "pending";
                    globalThis.reads = 0;
                    fetch("../payload", {credentials:"invalid", get method() { ++reads; }}).catch(e => globalThis.invalid = e.name);
                    fetch("../payload", {get credentials() { ++reads; return "omit"; }}).then(async response => {
                      const child = document.body.appendChild(document.createElement("iframe")).contentWindow;
                      child.savedResponse = response;
                      const getter = key => Object.getOwnPropertyDescriptor(child.Response.prototype, key).get;
                      let wrongReceiver;
                      try { getter("status").call(document); } catch (e) { wrongReceiver = e.name; }
                      const order = [];
                      const used = getter("bodyUsed").call(response);
                      const body = child.Response.prototype.text.call(response);
                      body.then(() => order.push("body"));
                      queueMicrotask(() => order.push("microtask"));
                      order.push("sync");
                      const text = await body;
                      fetchResult = JSON.stringify([response instanceof Response, response.status,
                        response.url, child.savedResponse === response, response instanceof child.Response,
                        getter("status").call(response), getter("url").call(response), wrongReceiver,
                        used, text, body instanceof child.Promise, order,
                        response.bodyUsed, getter("bodyUsed").call(response)]);
                    }).catch(error => fetchResult = "error:" + error.name);
                    "started"
                """)
                deadline = time.monotonic() + 5
                while page.evaluate("fetchResult") == "pending":
                    if time.monotonic() >= deadline:
                        self.fail("fetch response did not settle")
                self.assertEqual(
                    json.loads(page.evaluate("fetchResult")),
                    [
                        True,
                        200,
                        base + "/payload",
                        True,
                        False,
                        200,
                        base + "/payload",
                        "TypeError",
                        False,
                        "fetch-body",
                        True,
                        ["sync", "body", "microtask"],
                        True,
                        True,
                    ],
                )
                self.assertEqual(page.evaluate("reads + ':' + invalid"), "1:TypeError")
            finally:
                server.shutdown()
                worker.join()

    def test_fetch_delivery_and_cancellation(self):
        with (
            ThreadingHTTPServer(("127.0.0.1", 0), FetchHandler) as server,
            ThreadingHTTPServer(("127.0.0.1", 0), FetchHandler) as other,
            Browser() as browser,
        ):
            servers = (server, other)
            threads = [threading.Thread(target=s.serve_forever, args=(0.02,)) for s in servers]
            for thread in threads:
                thread.start()
            server.notified = threading.Event()
            server.release = threading.Event()
            base = f"http://127.0.0.1:{server.server_port}"
            try:
                profile = browser.new_profile()
                page = profile.new_page()
                page.goto(base + "/index")
                page.evaluate(f"globalThis.foreign='http://127.0.0.1:{other.server_port}/payload'")
                page.evaluate("""
                    globalThis.log = [];
                    Promise.all([
                      ...['text', 'json'].map(k => Response.prototype[k].call({}).catch(e => e.name)),
                      fetch('/missing').then(async r => {
                        const text = await r.text();
                        return [r.status, text, r.bodyUsed, await r.text().catch(e => e.name)];
                      }),
                      fetch('/json').then(async r => [(await r.json()).ok, r.bodyUsed]),
                      fetch('/payload').then(async r => [await r.json().catch(e => e.name), r.bodyUsed]),
                      fetch(foreign).catch(e => e.name),
                      fetch('/disconnect').catch(e => e.name)
                    ]).then(values => { log.push(values); return fetch('/notify') });
                    queueMicrotask(() => log.push('microtask'));
                    log.push('sync')
                """)
                self.assertTrue(server.notified.wait(5), "delivery required another evaluate")
                self.assertEqual(
                    json.loads(page.evaluate("JSON.stringify(log)")),
                    [
                        "sync",
                        "microtask",
                        [
                            "TypeError",
                            "TypeError",
                            [404, "fetch-body", True, "TypeError"],
                            [True, True],
                            ["SyntaxError", True],
                            "TypeError",
                            "TypeError",
                        ],
                    ],
                )
                for action in ("abort", "navigate", "page", "browser"):
                    server.started = threading.Event()
                    server.finished = threading.Event()
                    server.release.clear()
                    page.evaluate("""
                        globalThis.events = [];
                        globalThis.c = new AbortController();
                        c.signal.addEventListener('abort', e => events.push(e.target === c.signal));
                        fetch('/slow', {signal:c.signal}).then(
                          () => events.push('late'), e => events.push(e.name));
                        'started'
                    """)
                    self.assertTrue(server.started.wait(5))
                    if action == "abort":
                        page.evaluate("""
                            const first = {name:'AbortError'};
                            c.signal.addEventListener('abort', () => c.abort('nested'));
                            c.abort(first); c.abort('late');
                            if (c.signal.reason !== first) throw Error('abort reason changed');
                            events.push(c.signal.aborted);
                            fetch('/payload', {signal:c.signal}).catch(e => events.push(e === c.signal.reason));
                            'aborted'
                        """)
                    elif action == "navigate":
                        page.goto(base + "/new")
                    elif action == "page":
                        page.close()
                    else:
                        browser.close()
                    self.assertFalse(server.finished.is_set())
                    server.release.set()
                    self.assertTrue(server.finished.wait(5))
                    if action == "abort":
                        self.assertEqual(
                            page.evaluate("events.join()"), "true,true,AbortError,true"
                        )
                    elif action == "navigate":
                        self.assertEqual(page.evaluate("typeof events"), "undefined")
                    elif action == "page":
                        page = profile.new_page()
                        page.goto(base + "/index")
            finally:
                server.release.set()
                for s in servers:
                    s.shutdown()
                for thread in threads:
                    thread.join()

    def test_profile_environment_across_navigation(self):
        with (
            ThreadingHTTPServer(("127.0.0.1", 0), EnvironmentHandler) as server,
            Browser() as browser,
        ):
            server.observed = []
            server.lock = threading.Lock()
            origin = f"http://127.0.0.1:{server.server_port}"
            worker = threading.Thread(target=server.serve_forever)
            worker.start()

            def visit(i, tag):
                ua = f"Profile/{i}"
                profile = browser.new_profile(
                    environment={
                        "navigator": {"user_agent": ua},
                        "locale": {"language": tag},
                        "screen": {"width": 1400 + i},
                        "viewport": {"width": 800 + i},
                    }
                )
                page = profile.new_page()
                common = [ua, [tag], 1400 + i]
                expected = []
                for generation in range(2):
                    prefix = f"/{i}/{generation}/"
                    page.goto(origin + prefix + "start")
                    self.assertEqual(
                        json.loads(page.evaluate(ENV_PROBE)),
                        [tag, common + [800 + i], common + [300]],
                    )
                    for name in ("start", "index", "app.js", "child"):
                        expected.append((prefix + name, [ua], [f"{tag},{tag[:2]};q=0.9"]))
                page.request(
                    origin + f"/{i}/custom",
                    headers=[("user-agent", "Custom"), ("Accept-Language", "it")],
                )
                expected.append((f"/{i}/custom", ["Custom"], ["it"]))
                return expected

            try:
                with ThreadPoolExecutor(2) as pool:
                    jobs = [pool.submit(visit, i, tag) for i, tag in enumerate(("fr-FR", "de-DE"))]
                    expected = [row for job in jobs for row in job.result()]
                    self.assertEqual(sorted(expected), sorted(server.observed))
            finally:
                server.shutdown()
                worker.join()

    def test_request_trace_wait_timeout(self):
        # Trace selection is process-wide. Hold the response past multiple signal checks.
        code = """
import threading
from pyv8c import Browser, Response
release = threading.Event()
entered = threading.Event()
def load(request):
    entered.set()
    assert release.wait(5)
    return Response(200, b'ok')
with Browser() as browser:
    page = browser.new_profile(loader=load).new_page()
    page.evaluate('1')
    op = page.submit_request('https://fixture.invalid/test')
    try:
        assert entered.wait(3)
        try:
            op.result(0.1)
        except TimeoutError:
            pass
        else:
            raise AssertionError('expected a wait timeout')
    finally:
        release.set()
    assert op.result(3).body == b'ok'
"""
        run = subprocess.run(
            [sys.executable, "-c", code],
            env={**os.environ, "PYV8C_REQUEST_TRACE": "1"},
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        events = [json.loads(line) for line in run.stderr.splitlines()]
        names = [row["event"] for row in events]
        self.assertCountEqual(
            names,
            [
                "submitted",
                "wait_started",
                "owner_started",
                "resource_started",
                "wait_timeout",
                "response_body_received",
                "completion_posted",
                "owner_delivered",
                "waiter_completed",
                "result_returned",
            ],
        )
        linked = events[names.index("resource_started")]
        self.assertGreater(linked["ticket"], 0)
        self.assertGreater(linked["operation"], 0)
        for event in events:
            if "ticket" in event:
                self.assertEqual(event["ticket"], linked["ticket"])
            if event["component"] == "runtime" or event["event"] == "result_returned":
                self.assertEqual(event["operation"], linked["operation"])
                self.assertEqual(event["runtime"], linked["runtime"])

    def test_shared_document_lifecycle(self):
        markup = b"""<!doctype html><script>
            window.log = [document.body === null, document.readyState];
            document.onreadystatechange = () => log.push(document.readyState);
            window.phases = [];
            const parsed = 'DOMContentLoaded';
            window.addEventListener(parsed, e => {
                window.saved = e;
                phases.push(e.eventPhase);
            }, {capture: true, once: true});
            const removed = () => phases.push('unexpected');
            document.addEventListener(parsed, e => {
                log.push('dom');
                phases.push(e === saved, e.eventPhase);
                document.removeEventListener(parsed, removed);
                document.addEventListener(parsed, removed);
            });
            document.addEventListener(parsed, removed);
            window.addEventListener(parsed, e => phases.push(e === saved, e.eventPhase));
            window.onload = e => log.push(e.target === document ? 'load' : 'wrong');
            Promise.resolve().then(() => log.push('promise'));
            </script><script src="first.js"></script><script defer src="later.js"></script>
            <body><script>log.push(document.getElementById('after') === null)</script>
            <div id="after"></div>"""
        files = {
            "/main": markup + b'<iframe src="child"></iframe>',
            "/child": markup,
            "/first.js": b"log.push('first')",
            "/later.js": b"log.push('defer:' + document.readyState)",
            "/next": b"<p>next</p>",
        }

        class Documents(Echo):
            def do_GET(self):
                if self.path == "/start":
                    self.send_response(302)
                    self.send_header("Location", "/main")
                    self.end_headers()
                    return
                self.send_response(200)
                kind = "text/javascript" if self.path.endswith(".js") else "text/html"
                self.send_header("Content-Type", kind)
                self.end_headers()
                self.wfile.write(files[self.path])

        with ThreadingHTTPServer(("127.0.0.1", 0), Documents) as server, Browser() as browser:
            worker = threading.Thread(target=server.serve_forever, args=(0.02,))
            worker.start()
            try:
                page = browser.new_profile().new_page()
                base = f"http://127.0.0.1:{server.server_port}"
                self.assertEqual(
                    asyncio.run(page._navigate(base + "/start", 30).wait()), base + "/main"
                )
                for target in ("window", "frames[0]"):
                    self.assertEqual(
                        page.evaluate(f"{target}.log.join(',')"),
                        "true,loading,promise,first,true,interactive,defer:interactive,dom,complete,load",
                    )
                    self.assertEqual(
                        page.evaluate(
                            f"{target}.phases.concat({target}.saved.eventPhase, "
                            f"{target}.saved.currentTarget === null).join()"
                        ),
                        "1,true,2,true,3,0,true",
                    )
                page.goto(base + "/next")
                self.assertEqual(
                    page.evaluate("[length, typeof log, document.body.textContent].join()"),
                    "0,undefined,next",
                )
            finally:
                server.shutdown()
                worker.join()

    def test_concurrent_document_and_frame_delivery(self):
        # The first deferred script cannot finish until the other two requests arrive.
        second, child = threading.Event(), threading.Event()
        files = {
            "/": b"<script>window.order=[]</script><script defer src='/a.js'></script>"
            b"<script defer src='/b.js'></script><iframe src='/child'></iframe>",
            "/a.js": b"order.push('a')",
            "/b.js": b"order.push('b')",
            "/child": b"<script>window.loaded=true</script>",
        }

        class Resources(Echo):
            def do_GET(self):
                if self.path == "/a.js" and not (second.wait(5) and child.wait(5)):
                    self.send_error(504)
                    return
                self.send_response(200)
                mime = "text/javascript" if self.path.endswith("js") else "text/html"
                self.send_header("Content-Type", mime)
                self.end_headers()
                self.wfile.write(files[self.path])
                if self.path == "/b.js":
                    second.set()
                if self.path == "/child":
                    child.set()

        with ThreadingHTTPServer(("127.0.0.1", 0), Resources) as server, Browser() as browser:
            worker = threading.Thread(target=server.serve_forever, args=(0.02,))
            worker.start()
            try:
                page = browser.new_profile().new_page()
                page.goto(f"http://127.0.0.1:{server.server_port}/")
                self.assertEqual(
                    page.evaluate("order.concat(frames[0].loaded, document.readyState).join()"),
                    "a,b,true,complete",
                )
            finally:
                server.shutdown()
                worker.join()

    def test_dynamic_classic_scripts_and_replacement(self):
        started, release, delivered = threading.Event(), threading.Event(), threading.Event()
        files = {
            "/index": b"""<body><script>
                window.trace=[];
                const s=document.createElement('script');
                s.textContent='trace.push(document.currentScript===s)';
                document.head.appendChild(s); trace.push('after');
                s.remove(); document.body.appendChild(s);
                function insert(path) {
                    const el=document.createElement('script');
                    el.async=false; el.onload=()=>trace.push('ok'); el.onerror=()=>trace.push('error');
                    document.head.appendChild(el); el.src=path;
                    return el;
                }
                insert('/bad'); insert('/run').remove();
                window.onload=()=>trace.push('load');
            </script>""",
            "/run": b"trace.push(document.currentScript.src.endsWith('/run'))",
            "/next": b"<script>window.trace=['new']</script>",
            "/late": b"trace.push('stale')",
        }

        class Scripts(Echo):
            def do_GET(self):
                if self.path == "/late":
                    started.set()
                    release.wait(5)
                try:
                    self.send_response(200 if self.path in files else 404)
                    mime = "text/html" if self.path in ("/index", "/next") else "text/javascript"
                    self.send_header("Content-Type", mime)
                    self.end_headers()
                    self.wfile.write(files.get(self.path, b""))
                except ConnectionError:
                    pass
                finally:
                    if self.path == "/late":
                        delivered.set()

        with ThreadingHTTPServer(("127.0.0.1", 0), Scripts) as server, Browser() as browser:
            worker = threading.Thread(target=server.serve_forever, args=(0.02,))
            worker.start()
            try:
                page = browser.new_profile().new_page()
                base = f"http://127.0.0.1:{server.server_port}"
                page.goto(base + "/index")
                self.assertEqual(page.evaluate("trace.join()"), "true,after,error,true,ok,load")
                # Background scripts have no navigation waiter after load.
                page.evaluate("insert('/run');void 0")
                deadline = time.monotonic() + 5
                while int(page.evaluate("trace.length")) < 8:
                    if time.monotonic() >= deadline:
                        self.fail("post-load script did not run")
                    time.sleep(0.01)
                self.assertEqual(
                    page.evaluate("trace.join()"), "true,after,error,true,ok,load,true,ok"
                )
                page.evaluate("insert('/late');void 0")
                self.assertTrue(started.wait(3))
                page.goto(base + "/next")
                release.set()
                self.assertTrue(delivered.wait(3))
                self.assertEqual(page.evaluate("trace.join()"), "new")
            finally:
                release.set()
                server.shutdown()
                worker.join()

    def test_frame_navigation_and_detach(self):
        started, resume, done = threading.Event(), threading.Event(), threading.Event()
        requests = []

        class Frames(Echo):
            def do_GET(self):
                requests.append(self.path)
                if self.path == "/redirect":
                    self.send_response(302)
                    self.send_header("Location", "/child")
                    self.end_headers()
                    return
                if self.path == "/slow":
                    started.set()
                    resume.wait(5)
                try:
                    self.send_response(200)
                    self.send_header("Content-Type", "text/html")
                    self.end_headers()
                    body = (
                        b"<iframe id='nested'></iframe>"
                        if self.path == "/child"
                        else b"<p>child</p>"
                    )
                    self.wfile.write(body)
                except ConnectionError:
                    if self.path != "/slow":
                        raise
                finally:
                    if self.path == "/slow":
                        done.set()

        with ThreadingHTTPServer(("127.0.0.1", 0), Frames) as server, Browser() as browser:
            worker = threading.Thread(target=server.serve_forever, args=(0.02,))
            worker.start()
            try:
                page = browser.new_profile().new_page()
                url = f"http://127.0.0.1:{server.server_port}"

                def check_loads(expected):
                    deadline = time.monotonic() + 5
                    while time.monotonic() < deadline:
                        if page.evaluate("loads.join(',')") == expected:
                            return
                        time.sleep(0.01)
                    self.assertEqual(page.evaluate("loads.join(',')"), expected)

                page.evaluate(f"""
                    const loads = [], f = document.createElement('iframe');
                    f.onload = e => loads.push(e.isTrusted && (f.contentDocument
                        ? f.contentDocument.body.textContent : 'remote'));
                    f.src = 'http://localhost:{server.server_port}/redirect'; f.srcdoc = '<p>first</p>';
                    document.body.appendChild(f);
                    const proxy = f.contentWindow;
                """)
                check_loads("first")
                page.evaluate("""
                    const nav = Object.getOwnPropertyDescriptor(window, 'navigator').get;
                    const originalNav = nav.call(proxy);
                """)
                page.evaluate("f.removeAttribute('srcdoc')")
                check_loads("first,remote")
                self.assertEqual(requests, ["/redirect", "/child"])
                self.assertEqual(
                    page.evaluate("""
                        [proxy.window===proxy, proxy.self===proxy, proxy.frames===proxy,
                         proxy.parent===window, proxy.top===window, proxy.length===1,
                         proxy.closed===false, proxy[0]===proxy.frames[0],
                         (()=>{try {return proxy[1]} catch(e) {return e.name}})(),
                         typeof proxy[Symbol.toStringTag],
                         typeof proxy[Symbol.hasInstance]].join(',')
                    """),
                    "true,true,true,true,true,true,true,true,SecurityError,undefined,undefined",
                )
                self.assertEqual(
                    page.evaluate("try{proxy[Symbol.iterator]}catch(e){e.name}"), "SecurityError"
                )
                self.assertEqual(
                    page.evaluate("try {proxy.document} catch(e) {e.name}"), "SecurityError"
                )
                self.assertEqual(
                    page.evaluate("try {nav.call(proxy)} catch(e) {e.name}"), "SecurityError"
                )
                page.evaluate("f.srcdoc = '<b>back</b>'")
                check_loads("first,remote,back")
                self.assertEqual(
                    page.evaluate(
                        "nav.call(proxy) === proxy.navigator && originalNav !== proxy.navigator"
                    ),
                    "true",
                )
                self.assertEqual(page.evaluate("proxy === f.contentWindow"), "true")
                page.evaluate(f"f.src = '{url}/slow'; f.removeAttribute('srcdoc')")
                self.assertTrue(started.wait(5))
                page.evaluate("document.body.removeChild(f)")
                resume.set()
                self.assertTrue(done.wait(5))
                self.assertEqual(
                    page.evaluate("proxy.closed && proxy.parent === null && proxy.top === null"),
                    "true",
                )
                page.evaluate("f.srcdoc = 'again'; document.body.appendChild(f)")
                check_loads("first,remote,back,again")
                self.assertEqual(page.evaluate("proxy === f.contentWindow"), "false")
            finally:
                resume.set()
                server.shutdown()
                worker.join()

    def test_native_and_passthrough(self):
        calls = []
        with ThreadingHTTPServer(("127.0.0.1", 0), Echo) as server, Browser() as browser:
            worker = threading.Thread(target=server.serve_forever, args=(0.02,))
            worker.start()
            try:
                url = f"http://127.0.0.1:{server.server_port}/echo"
                for options in [
                    {},
                    dict(
                        interceptor=lambda r: calls.append(("i", r)),
                        loader=lambda r: calls.append(("l", r)),
                    ),
                ]:
                    page = browser.new_profile(**options).new_page()
                    op = page.submit_request(url, method="post", body=b"a\x00\xff")
                    result = op.result(3)
                    page.close()
                    self.assertEqual(result, op.result())
                    self.assertEqual(
                        (result.url, result.status, result.body), (url, 201, b"a\x00\xff")
                    )
                    self.assertEqual(
                        [v for k, v in result.headers if k == "x-test"], [b"one", b"two"]
                    )
                self.assertEqual([k for k, r in calls], ["i", "l"])
                self.assertIsInstance(calls[0][1], Request)
                self.assertIs(calls[0][1], calls[1][1])
            finally:
                server.shutdown()
                worker.join()

    def test_interceptor_redirect_loader_and_cookies(self):
        calls = []

        def intercept(r):
            calls.append(r)
            if r.url.endswith("/start"):
                return Response(
                    302, headers=(("Location", b"/next"), ("Set-Cookie", b"session=test; Path=/"))
                )

        def load(r):
            self.assertTrue(r.url.endswith("/next"))
            self.assertIn(("cookie", "session=test"), r.headers)
            return Response(200, b"\xff\x00")

        with Browser() as browser:
            page = browser.new_profile(interceptor=intercept, loader=load).new_page()
            op = page.submit_request("https://fixture.invalid/start#x", method="post", body=b"x")
            self.assertEqual(
                asyncio.run(op.wait()),
                Response(200, b"\xff\x00", (), "https://fixture.invalid/next"),
            )
            self.assertEqual([(r.method, r.body) for r in calls], [("POST", b"x"), ("GET", b"")])

    def test_exception_types_and_recovery(self):
        def fail(r):
            raise LookupError(r.url)

        with Browser() as browser:
            for key in ("loader", "interceptor"):
                page = browser.new_profile(**{key: fail}).new_page()
                op = page.submit_request("https://fixture.invalid/fail")
                with self.assertRaisesRegex(LookupError, "fixture.invalid/fail"):
                    asyncio.run(op.wait())
                with self.assertRaises(LookupError):
                    op.result()
                self.assertEqual(page.evaluate("2+2"), "4")
            page = browser.new_profile(loader=lambda _: False).new_page()
            with self.assertRaises(TypeError):
                page.submit_request("https://fixture.invalid/").result()

    def test_four_workers_and_owner_progress(self):
        async def run(page):
            ops = [page.submit_request(f"https://fixture.invalid/{i}") for i in range(4)]
            barrier.wait(5)
            try:
                self.assertEqual(page.evaluate("6*7"), "42")
            finally:
                resume.set()
            return await asyncio.gather(*(op.wait() for op in ops))

        barrier = threading.Barrier(5)
        resume = threading.Event()
        ids = set()
        lock = threading.Lock()

        def load(r):
            with lock:
                ids.add(threading.get_ident())
            barrier.wait(5)
            self.assertTrue(resume.wait(5))
            return Response(200, r.url[-1].encode())

        with Browser() as browser:
            page = browser.new_profile(loader=load).new_page()
            self.assertEqual([v.body for v in asyncio.run(run(page))], [b"0", b"1", b"2", b"3"])
            self.assertEqual(len(ids), 4)
            self.assertNotIn(threading.get_ident(), ids)

    def test_cancel_queued_and_async(self):
        entered = threading.Barrier(5)
        release = threading.Event()
        called = threading.Event()

        def loader(r):
            if r.url.endswith("/queued"):
                called.set()
            else:
                entered.wait(5)
                release.wait(5)
            return Response(200)

        async def cancel(op):
            task = asyncio.create_task(op.wait())
            await asyncio.sleep(0)
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task

        with Browser() as browser:
            page = browser.new_profile(loader=loader).new_page()
            busy = [page.submit_request("https://fixture.invalid/busy") for _ in range(4)]
            try:
                entered.wait(5)
                op = page.submit_request("https://fixture.invalid/queued")
                asyncio.run(cancel(op))
                with self.assertRaises(NativeError) as error:
                    op.result(2)
                self.assertEqual(error.exception.status, 4)
            finally:
                release.set()
            for active in busy:
                self.assertEqual(active.result(2).status, 200)
            self.assertFalse(called.is_set())

    def test_retained_result_does_not_retain_closed_profile_loader(self):
        for scope in ("browser", "profile"):
            with self.subTest(scope=scope), Browser() as browser:

                def loader(_):
                    return Response(200, b"done")

                ref = weakref.ref(loader)
                profile = browser.new_profile(loader=loader)
                page = profile.new_page()
                del loader
                op = page.submit_request("https://fixture.invalid/")
                self.assertEqual(op.result(3).body, b"done")
                (browser if scope == "browser" else profile).close()
                gc.collect()
                self.assertIsNone(ref())
                self.assertEqual(op.result(3).body, b"done")

    def test_cancel_before_owner_setup(self):
        entered = threading.Event()
        release = threading.Event()

        def hold():
            entered.set()
            release.wait(5)

        with Browser() as browser:
            profile = browser.new_profile()
            profile.web_api_overrides.method("Document", "hasFocus", hold)
            page = profile.new_page()
            running = page.submit("document.hasFocus(); 42")
            try:
                self.assertTrue(entered.wait(3))
                # Even invalid input must not reach provider validation after queued cancellation.
                queued = page.submit_request("https://fixture.invalid/", method="bad method")
                queued.cancel()
            finally:
                release.set()
            self.assertEqual(running.result(3), "42")
            with self.assertRaises(NativeError) as caught:
                queued.result(3)
            self.assertEqual(caught.exception.status, 4)
            self.assertEqual(page.evaluate("1+1"), "2")

    def test_late_callback(self):
        for action in ("cancel", "replace", "page", "profile", "browser", "deadline"):
            with self.subTest(action=action), Browser() as browser:
                entered = threading.Event()
                release = threading.Event()
                done = threading.Event()
                inspected = threading.Event()

                class LateResponse(Response):
                    @property
                    def body(self):
                        inspected.set()
                        return b"stale"

                    def __del__(self):
                        done.set()

                def load(r):
                    if r.url.endswith("read"):
                        return Response(200, dict(r.headers).get("cookie", "").encode())
                    entered.set()
                    self.assertTrue(release.wait(6))
                    return LateResponse(200, b"stale", (("Set-Cookie", b"late=1; Path=/"),))

                profile = browser.new_profile(loader=load)
                page = profile.new_page()
                op = page.submit_request(
                    "https://fixture.invalid/block", timeout=0.5 if action == "deadline" else 10
                )
                try:
                    self.assertTrue(entered.wait(3))
                    if action == "cancel":
                        op.cancel()
                    if action == "replace":
                        page.replace_document()
                    if action == "page":
                        page.close()
                    if action == "profile":
                        profile.close()
                    if action == "browser":
                        browser.close()
                    with self.assertRaises(
                        TimeoutError if action == "deadline" else NativeError
                    ) as caught:
                        op.result(2)
                    if action == "deadline":
                        self.assertIn("status=14", str(caught.exception))
                    else:
                        self.assertEqual(caught.exception.status, 11 if action == "replace" else 4)
                finally:
                    release.set()
                    self.assertTrue(done.wait(3))
                    self.assertFalse(inspected.is_set())
                if action not in ("profile", "browser"):
                    self.assertEqual(
                        profile.new_page()
                        .submit_request("https://fixture.invalid/read")
                        .result()
                        .body,
                        b"",
                    )
