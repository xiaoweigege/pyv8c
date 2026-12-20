"""Count actual loopback requests; never infer a cache hit from elapsed time."""

import asyncio
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from pyv8c import Browser, NativeError, Response

ORIGIN = "http://127.0.0.1:1"


class Origin(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def serve(self):
        server = self.server
        data = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        with server.lock:
            server.calls.append(
                (
                    self.command,
                    self.path,
                    dict((k.lower(), v) for k, v in self.headers.items()),
                    data,
                )
            )
            n = len(server.calls)
        if (
            self.path == "/slow"
            and self.command == "OPTIONS"
            or self.path == "/racing"
            and self.command == "GET"
            and n == 1
        ):
            server.entered.set()
            server.release.wait(6)
        h = {}
        body = str(n).encode()
        status = 200
        if self.path != "/bad-response" or self.command == "OPTIONS":
            h["Access-Control-Allow-Origin"] = (
                "*" if self.path == "/wild" else self.headers.get("Origin", ORIGIN)
            )
            h["Access-Control-Allow-Credentials"] = "true"
        if self.command == "OPTIONS":
            status = 302 if self.path == "/redirect-options" else 204
            body = b""
            h["Access-Control-Allow-Methods"] = (
                "DELETE" if self.path == "/bad-method" else "PUT, GET"
            )
            h["Access-Control-Allow-Headers"] = (
                "*" if self.path == "/star" else "X-B, X-A, Authorization, Content-Type"
            )
            h["Access-Control-Max-Age"] = "0" if self.path == "/zero" else "600"
            h["Set-Cookie"] = "preflight=forbidden; Path=/"
        elif self.path == "/seed":
            h["Set-Cookie"] = "test=1; Path=/"
        elif self.path == "/redirect":
            status = 307
            h["Location"] = "/target"
        elif self.path == "/etag":
            if self.headers.get("If-None-Match") == '"v1"':
                status = 304
                body = b""
                h["Cache-Control"] = "max-age=60"
                h["X-Revalidated"] = "yes"
            else:
                h["Cache-Control"] = "no-cache"
                h["ETag"] = '"v1"'
        elif self.path == "/dates":
            if self.headers.get("If-Modified-Since"):
                status = 304
                body = b""
            h["Last-Modified"] = "Wed, 21 Oct 2015 07:28:00 GMT"
            h["Expires"] = "Wed, 21 Oct 2015 07:28:01 GMT"
        elif self.path in (
            "/cache",
            "/racing",
            "/vary",
            "/old",
            "/private",
            "/never",
            "/star-vary",
        ):
            h["Cache-Control"] = "private, max-age=120"
            if self.path == "/vary":
                h["Vary"] = "X-A"
            if self.path == "/old":
                h["Age"] = "121"
            if self.path == "/never":
                h["Cache-Control"] = "no-store, max-age=60"
            if self.path == "/star-vary":
                h["Vary"] = "*"
            if self.path == "/private":
                h["Set-Cookie"] = "id=2"
        try:
            self.send_response(status)
            for k, v in h.items():
                self.send_header(k, v)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except ConnectionResetError, BrokenPipeError, ConnectionAbortedError:
            pass

    do_OPTIONS = do_GET = do_PUT = do_POST = serve


class Policy(unittest.TestCase):
    def setUp(self):
        self.server = s = ThreadingHTTPServer(("127.0.0.1", 0), Origin)
        s.calls = []
        s.lock = threading.Lock()
        s.entered = threading.Event()
        s.release = threading.Event()
        t = threading.Thread(target=s.serve_forever, args=(0.01,))
        t.start()
        self.addCleanup(s.server_close)
        self.addCleanup(t.join)
        self.addCleanup(s.shutdown)
        self.browser = Browser()
        self.addCleanup(self.browser.close)
        self.addCleanup(s.release.set)
        self.base = f"http://127.0.0.1:{s.server_port}"
        self.profile = self.browser.new_profile()
        self.page = self.profile.new_page()

    def send(self, path, **kw):
        return self.page.submit_request(self.base + path, **kw).result(4)

    def methods(self):
        with self.server.lock:
            return [e[0] for e in self.server.calls]

    def test_permissions_and_origin_isolation(self):
        self.send("/seed")
        for origin in (ORIGIN, ORIGIN, "http://127.0.0.1:2"):
            self.send(
                "/put",
                method="PUT",
                headers=[("X-B", "x"), ("X-A", "y")],
                body=b"payload",
                cors_origin=origin,
            )
        self.assertEqual(self.methods(), ["GET", "OPTIONS", "PUT", "PUT", "OPTIONS", "PUT"])
        _, _, h, data = self.server.calls[1]
        self.assertEqual(h["access-control-request-method"], "PUT")
        self.assertEqual(h["access-control-request-headers"], "x-a,x-b")
        self.assertNotIn("cookie", h)
        self.assertEqual(data, b"")
        self.assertEqual(self.server.calls[2][2]["cookie"], "test=1")
        self.assertEqual(self.server.calls[2][3], b"payload")

    def test_negative_and_actual_checks(self):
        for path in ("/bad-method", "/wild", "/redirect-options", "/bad-response", "/bad-response"):
            with self.assertRaises(NativeError) as err:
                self.send(path, method="PUT", cors_origin=ORIGIN)
            self.assertEqual(err.exception.status, 15)
        with self.assertRaises(NativeError):
            self.send(
                "/star",
                cors_origin=ORIGIN,
                credentials="omit",
                headers=[("Authorization", "opaque")],
            )
        self.assertEqual(self.methods(), ["OPTIONS"] * 4 + ["PUT", "PUT", "OPTIONS"])
        self.assertNotIn("authorization", self.server.calls[-1][2])

    def test_redirect_preflight_and_zero_ttl(self):
        self.send("/redirect", cors_origin=ORIGIN, method="PUT")
        for _ in range(2):
            self.send("/zero", cors_origin=ORIGIN, method="PUT")
        self.assertEqual(self.methods(), ["OPTIONS", "PUT"] * 4)
        self.assertEqual(self.server.calls[2][1], "/target")

    def test_cache_revalidation(self):
        self.assertEqual(self.send("/etag").body, b"1")
        self.assertIn(("x-revalidated", b"yes"), self.send("/etag").headers)
        self.assertEqual(self.send("/etag").body, b"1")
        self.assertEqual(self.send("/dates").body, b"3")
        self.assertEqual(self.send("/dates").body, b"3")
        self.assertEqual(self.methods(), ["GET"] * 4)

    def test_bypass_and_vary(self):
        for path in ("/old", "/never", "/private", "/star-vary"):
            self.assertNotEqual(self.send(path).body, self.send(path).body)
        for k, v in [("Authorization", "test"), ("Cache-Control", "no-store")]:
            self.assertNotEqual(
                self.send("/cache", headers=[(k, v)]).body,
                self.send("/cache", headers=[(k, v)]).body,
            )
        bodies = [self.send("/vary", headers=[("X-A", v)]).body for v in ("a", "b", "a")]
        self.assertEqual(bodies, [b"13", b"14", b"13"])

    def test_partition_and_mutation(self):
        self.assertEqual(self.send("/cache").body, b"1")
        other = self.profile.new_page()
        self.assertEqual(other.submit_request(self.base + "/cache").result().body, b"1")
        self.assertEqual(self.send("/cache", cors_origin=ORIGIN).body, b"2")
        self.assertEqual(self.send("/cache", credentials="omit").body, b"3")
        self.assertEqual(
            self.browser.new_profile()
            .new_page()
            .submit_request(self.base + "/cache")
            .result()
            .body,
            b"4",
        )
        self.send("/cache", method="POST")
        self.assertEqual(self.send("/cache").body, b"6")
        self.assertEqual(self.send("/cache", headers=[("Cache-Control", "no-cache")]).body, b"7")

    def test_late_get_cannot_overwrite_newer_fill(self):
        old = self.page.submit_request(self.base + "/racing")
        self.assertTrue(self.server.entered.wait(3))
        self.assertEqual(self.send("/racing").body, b"2")
        self.server.release.set()
        self.assertEqual(old.result(3).body, b"1")
        self.assertEqual(self.send("/racing").body, b"2")
        self.assertEqual(self.methods(), ["GET", "GET"])

    def test_inflight_get_cannot_restore_old_data(self):
        op = self.page.submit_request(self.base + "/racing")
        self.assertTrue(self.server.entered.wait(3))
        self.send("/racing", method="POST")
        self.server.release.set()
        self.assertEqual(op.result(3).body, b"1")
        self.assertEqual(self.send("/racing").body, b"3")

    def test_cancel_preflight(self):
        op = self.page.submit_request(self.base + "/slow", method="PUT", cors_origin=ORIGIN)
        self.assertTrue(self.server.entered.wait(3))
        op.cancel()
        with self.assertRaises(NativeError) as err:
            op.result(2)
        self.assertEqual(err.exception.status, 4)
        self.server.release.set()
        self.send("/slow", method="PUT", cors_origin=ORIGIN)
        self.assertEqual(self.methods(), ["OPTIONS", "OPTIONS", "PUT"])

    def test_close_inflight(self):
        op = self.page.submit_request(self.base + "/racing")
        self.assertTrue(self.server.entered.wait(3))
        self.profile.close()
        with self.assertRaises(NativeError) as err:
            op.result(2)
        self.assertEqual(err.exception.status, 4)
        self.assertEqual(self.browser.new_profile().new_page().evaluate("6*7"), "42")

    def test_callback_preflight_and_cache_precedence(self):
        calls = []

        def intercept(req):
            calls.append(req)
            if req.method == "OPTIONS":
                return Response(
                    204,
                    headers=(
                        ("Access-Control-Allow-Origin", b"*"),
                        ("Access-Control-Allow-Methods", b"PUT"),
                    ),
                )
            if req.method == "PUT":
                return Response(200, b"local", (("Access-Control-Allow-Origin", b"*"),))
            if len(calls) == 4:
                return Response(201, b"override")

        self.page = self.browser.new_profile(interceptor=intercept).new_page()
        self.assertEqual(
            self.send("/put", cors_origin=ORIGIN, method="PUT", credentials="omit", body=b"x").body,
            b"local",
        )
        self.assertEqual(calls[0].body, b"")
        self.assertEqual(calls[1].body, b"x")
        self.assertEqual([self.send("/cache").body for _ in range(3)], [b"1", b"override", b"1"])
        self.assertEqual(self.methods(), ["GET"])

    def test_deadline_covers_preflight(self):
        op = self.page.submit_request(
            self.base + "/slow", method="PUT", cors_origin=ORIGIN, timeout=0.5
        )
        self.assertTrue(self.server.entered.wait(2))
        with self.assertRaisesRegex(TimeoutError, "status=14"):
            op.result(3)
        self.server.release.set()
        self.assertEqual(self.methods(), ["OPTIONS"])

    def test_busy_sibling_does_not_block_network_or_script(self):
        entered = threading.Event()
        self.profile.close()
        self.profile = self.browser.new_profile()
        self.profile.web_api_overrides.method("Document", "hasFocus", entered.set)
        self.page = self.profile.new_page()
        sibling = self.profile.new_page()
        # Hold an already submitted response until the other owner is executing JS.
        # Cookie participates in the cache key. Keep the cache probe independent of /seed.
        inflight = sibling.submit_request(self.base + "/racing", credentials="omit")
        self.assertTrue(self.server.entered.wait(2))
        running = self.page.submit("document.hasFocus(); while(true){}", timeout=8)
        try:
            self.assertTrue(entered.wait(2))
            self.server.release.set()
            self.assertEqual(inflight.result(2).body, b"1")
            self.assertEqual(sibling.submit("6 * 7").result(2), "42")
            self.assertEqual(sibling.submit_request(self.base + "/seed").result(2).status, 200)
            self.page.close()
            with self.assertRaises(NativeError) as stopped:
                running.result(2)
            self.assertEqual(stopped.exception.status, 4)
        finally:
            running.cancel()
        sibling.close()
        # Network state survives the last group and never leaks into another Profile.
        replacement = self.profile.new_page()
        self.assertEqual(
            replacement.submit_request(self.base + "/racing", credentials="omit").result(2).body,
            b"1",
        )
        replacement.submit_request(self.base + "/read").result(2)
        self.assertEqual(self.server.calls[-1][2]["cookie"], "test=1")
        other = self.browser.new_profile().new_page()
        other.submit_request(self.base + "/read").result(2)
        self.assertNotIn("cookie", self.server.calls[-1][2])
        self.assertEqual(self.methods(), ["GET"] * 4)

    def test_threaded_profile_access(self):
        pages = [self.profile.new_page() for _ in range(4)]
        barrier = threading.Barrier(4)
        self.send("/cache")

        def access(p):
            barrier.wait(5)
            return [p.submit_request(self.base + "/cache").result(3).body for _ in range(8)]

        with ThreadPoolExecutor(max_workers=4) as pool:
            self.assertEqual(list(pool.map(access, pages)), [[b"1"] * 8] * 4)
        self.assertEqual(self.methods(), ["GET"])

    def test_concurrent_pages(self):
        async def run():
            pages = [self.profile.new_page() for _ in range(4)]
            self.send("/cache")
            self.send("/put", cors_origin=ORIGIN, method="PUT")
            ops = [p.submit_request(self.base + "/cache") for p in pages]
            ops.extend(
                p.submit_request(self.base + "/put", cors_origin=ORIGIN, method="PUT")
                for p in pages
            )
            results = await asyncio.gather(*(op.wait() for op in ops))
            self.assertEqual([v.body for v in results[:4]], [b"1"] * 4)
            self.assertEqual(self.methods(), ["GET", "OPTIONS"] + ["PUT"] * 5)

        asyncio.run(run())
