"""The wreq bridge: option translation, request mapping, responses and lifecycle."""
import asyncio
import gzip
import sys
import threading
import time
import zlib
from datetime import timedelta
from types import SimpleNamespace

import brotli
import pytest
import zstandard

from pyv8c import RequestTimeout
from pyv8c.foundation.host_errors import HostStateError, LoadFailure
from pyv8c.network import registry
from pyv8c.network.assembly import assemble_backend
from pyv8c.network.models import NetworkRequest, NetworkUnavailableError, RequestHandle
from pyv8c.network.wreq import WreqTransport


class FakeStatusCode:
    def __init__(self, code, reason):
        self.code, self.reason = code, reason

    def as_int(self):
        return self.code

    def __str__(self):
        return f"{self.code} {self.reason}".strip()


class FakeVersion:
    """Match wreq's builtins Version: stringified, with no ``name`` attribute."""

    def __init__(self, name):
        self._name = name

    def __str__(self):
        return f"Version.{self._name}"

    __repr__ = __str__


class FakeResponse:
    def __init__(self, url, *, status=200, reason="OK", version="HTTP_11",
                 headers=None, body=b"wreq-ok", history=()):
        self.url = url
        self.status = FakeStatusCode(status, reason)
        self.version = FakeVersion(version)
        self.headers = tuple(headers if headers is not None else (
            (b"Content-Type", b"text/plain"),
            (b"X-Latin", b"caf\xe9"),
            (b"Set-Cookie", b"a=1; Path=/"),
            (b"Set-Cookie", b"b=2; Path=/"),
        ))
        self.body = body
        self.history = tuple(history)

    async def bytes(self):
        return memoryview(self.body)


def install_fake_wreq(monkeypatch, *, response=None, client_error=None):
    """Put a fake wreq module where the transport imports it."""
    state = SimpleNamespace(clients=[], calls=[], proxies=[], jars_created=0)

    class Method:
        GET, HEAD, POST, PUT = "GET", "HEAD", "POST", "PUT"
        DELETE, OPTIONS, TRACE, PATCH = "DELETE", "OPTIONS", "TRACE", "PATCH"

    class Policy:
        @staticmethod
        def none():
            return "policy-none"

    class Jar:
        def __init__(self):
            state.jars_created += 1

    class OrigHeaderMap:
        def __init__(self, init=None, capacity=None):
            self.names = list(init or [])

    class Proxy:
        def __init__(self, url):
            self.url = url

        @staticmethod
        def all(url):
            state.proxies.append(url)
            return Proxy(url)

    class Profile:
        Chrome98 = "chrome-98"
        Chrome152 = "chrome-152"
        Chrome154 = "chrome-154"
        Firefox152 = "firefox-152"

    class Platform:
        Windows, MacOS, Linux = "windows", "macos", "linux"
        Android, IOS = "android", "ios"

    class Emulation:
        def __init__(self, profile=None, platform=None, http2=True, headers=True):
            self.profile, self.platform, self.http2, self.headers = (
                profile, platform, http2, headers)

    class Call:
        def __init__(self, url, kwargs):
            self.url, self.kwargs = url, kwargs

        async def __aenter__(self):
            if self.url.endswith("/hang"):
                await asyncio.sleep(60)
            if callable(response):
                return response(self.url, self.kwargs)
            return response if response is not None else FakeResponse(self.url)

        async def __aexit__(self, *exc):
            return False

    class Client:
        def __init__(self, **options):
            if client_error is not None:
                raise client_error
            self.options, self.closed = options, False
            state.clients.append(self)

        def request(self, method, url, **kwargs):
            state.calls.append((method, url, kwargs))
            return Call(url, kwargs)

        def close(self):
            self.closed = True

    module = SimpleNamespace(Client=Client, Method=Method, Policy=Policy, Jar=Jar,
                             OrigHeaderMap=OrigHeaderMap, Proxy=Proxy, Profile=Profile,
                             Platform=Platform, Emulation=Emulation)
    monkeypatch.setitem(sys.modules, "wreq", module)
    state.module = module
    return state


def _backend(proxy):
    browser = SimpleNamespace(
        real_network=True, http_engine="wreq", ws_engine=None,
        http_options={}, ws_options={},
    )
    return assemble_backend(browser, proxy=proxy)


def _submit(transport, request, remaining=None):
    return transport.submit_request(request, RequestHandle(),
                                    remaining or (lambda: request.timeout))


def _wait_for(predicate, timeout=3.0):
    deadline = time.monotonic() + timeout
    while not predicate() and time.monotonic() < deadline:
        time.sleep(0.01)
    return predicate()


def test_the_registry_lists_wreq_with_proxy_support(monkeypatch):
    install_fake_wreq(monkeypatch)
    assert "wreq" in registry.transport_names("http")
    assert registry.accepts_proxy("wreq") is True
    assert registry.accepted_option_keys("wreq") is None


def test_missing_wreq_names_the_package(monkeypatch):
    monkeypatch.setitem(sys.modules, "wreq", None)
    with pytest.raises(NetworkUnavailableError, match="wreq"):
        registry.create_transport("wreq")


def test_installed_wreq_without_client_is_named(monkeypatch):
    monkeypatch.setitem(sys.modules, "wreq", SimpleNamespace())
    with pytest.raises(NetworkUnavailableError, match="Client"):
        registry.create_transport("wreq")


def test_refused_client_options_release_the_loop_thread(monkeypatch):
    install_fake_wreq(monkeypatch, client_error=TypeError("unexpected keyword argument"))
    before = sum(thread.name.endswith("-wreq-loop") for thread in threading.enumerate())
    with pytest.raises(TypeError, match="was refused"):
        registry.create_transport("wreq", options={"bogus": 1})
    after = sum(thread.name.endswith("-wreq-loop") for thread in threading.enumerate())
    assert after == before


def test_default_session_uses_newest_chrome_without_headers_and_pins_direct(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        client = state.clients[0]
        assert client.options["no_proxy"] is True
        assert "proxies" not in client.options
        emulation = client.options["emulation"]
        assert emulation.profile == "chrome-154"
        assert emulation.platform == {
            "darwin": "macos", "win32": "windows"}.get(sys.platform, "linux")
        assert emulation.http2 is True
        assert emulation.headers is False
        assert all(client.options[name] is False
                   for name in ("gzip", "brotli", "deflate", "zstd"))
    finally:
        transport.close()
    assert client.closed


def test_explicit_decompression_flags_are_kept(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq", options={"gzip": True})
    try:
        client = state.clients[0]
        assert client.options["gzip"] is True
        assert client.options["brotli"] is False
    finally:
        transport.close()


@pytest.mark.parametrize("platform,expected", [
    ("darwin", "macos"), ("win32", "windows"), ("linux", "linux"),
])
def test_default_emulation_platform_follows_the_host(monkeypatch, platform, expected):
    monkeypatch.setattr(sys, "platform", platform)
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        assert state.clients[0].options["emulation"].platform == expected
    finally:
        transport.close()


def test_explicit_emulation_is_passed_through(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    chosen = object()
    transport = registry.create_transport("wreq", options={"emulation": chosen})
    try:
        assert state.clients[0].options["emulation"] is chosen
    finally:
        transport.close()


def test_a_context_proxy_becomes_a_wreq_proxy(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    backend = _backend("http://user:pass@proxy.test:3128")
    try:
        options = backend.http.session.options
        assert state.proxies == ["http://user:pass@proxy.test:3128"]
        assert [proxy.url for proxy in options["proxies"]] == [
            "http://user:pass@proxy.test:3128"]
        assert "proxy" not in options
        assert "no_proxy" not in options
    finally:
        backend.close()


@pytest.mark.parametrize("proxy", [None, ""])
def test_no_proxy_configured_pins_wreq_direct(monkeypatch, proxy):
    install_fake_wreq(monkeypatch)
    backend = _backend(proxy)
    try:
        options = backend.http.session.options
        assert options["no_proxy"] is True
        assert "proxies" not in options
    finally:
        backend.close()


def test_an_engines_own_proxies_are_left_alone(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    options = {"proxies": ["custom"]}
    browser = SimpleNamespace(
        real_network=True, http_engine="wreq", ws_engine=None,
        http_options=options, ws_options={},
    )
    backend = assemble_backend(browser, proxy=None)
    try:
        client_options = state.clients[0].options
        assert client_options["proxies"] == ["custom"]
        assert "no_proxy" not in client_options
    finally:
        backend.close()


@pytest.mark.parametrize("given,expected", [
    (20, timedelta(seconds=20)),
    (3.5, timedelta(seconds=3.5)),
    (timedelta(seconds=2), timedelta(seconds=2)),
])
def test_numeric_timeouts_become_timedeltas(monkeypatch, given, expected):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq", options={"timeout": given})
    try:
        assert state.clients[0].options["timeout"] == expected
    finally:
        transport.close()


def test_a_request_is_translated_into_the_wreq_contract(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        request = NetworkRequest(
            url="https://example.test/path?q=1",
            method="post",
            headers={"User-Agent": "UA", "Accept": "text/html", "Priority": "u=1"},
            body=b"abc=1",
            timeout=1.5,
            options={"emulation": "custom", "version": "v2", "unsupported": "ignored"},
        )
        response = _submit(transport, request).result(timeout=3)
        method, url, kwargs = state.calls[-1]
        assert method == "POST" and url == request.url
        assert kwargs["headers"] == request.headers
        orig_headers = kwargs["orig_headers"]
        assert isinstance(orig_headers, state.module.OrigHeaderMap)
        assert orig_headers.names == [
            "Host", "Content-Length", "User-Agent", "Accept", "Priority"]
        assert kwargs["body"] == b"abc=1"
        assert kwargs["timeout"] == timedelta(milliseconds=1501)
        assert kwargs["redirect"] == "policy-none"
        assert isinstance(kwargs["cookie_provider"], state.module.Jar)
        assert kwargs["emulation"] == "custom"
        assert kwargs["version"] == "v2"
        assert "unsupported" not in kwargs
        assert "proxy" not in kwargs

        assert response.status == 200
        assert response.status_text == "OK"
        assert response.headers == {
            "content-type": "text/plain",
            "x-latin": "caf\u00e9",
            "set-cookie": ["a=1; Path=/", "b=2; Path=/"],
        }
        assert response.http_version == "http/1.1"
        assert response.body == b"wreq-ok"
        assert response.redirected is False
        assert response.elapsed is not None and response.elapsed >= 0
        assert response.download_size == len(b"wreq-ok")
        assert response.header_size > 0
        assert response.response_size == response.download_size + response.header_size
    finally:
        transport.close()


def test_each_request_gets_its_own_empty_cookie_jar_and_can_override_orig_headers(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        for _ in range(2):
            _submit(transport, NetworkRequest(
                url="http://fixture.test/", timeout=1,
                headers={"X-One": "1"},
                options={"orig_headers": ["X-One"]},
            )).result(timeout=3)
        first, second = state.calls[-2][2], state.calls[-1][2]
        assert isinstance(first["cookie_provider"], state.module.Jar)
        assert isinstance(second["cookie_provider"], state.module.Jar)
        assert first["cookie_provider"] is not second["cookie_provider"]
        assert first["orig_headers"] == ["X-One"]
        assert state.jars_created >= 2
    finally:
        transport.close()


def test_default_orig_headers_put_chrome_transport_headers_first(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        _submit(transport, NetworkRequest(
            url="https://fixture.test/", timeout=1,
            headers={"Connection": "keep-alive", "sec-ch-ua-platform": '"macOS"',
                     "User-Agent": "UA"},
        )).result(timeout=3)
        get_orig = state.calls[-1][2]["orig_headers"]
        assert get_orig.names == [
            "Host", "Connection", "sec-ch-ua-platform", "User-Agent"]
        _submit(transport, NetworkRequest(
            url="https://other.test/", method="POST", timeout=1, body=b"x",
            headers={"Connection": "keep-alive", "User-Agent": "UA"},
        )).result(timeout=3)
        post_orig = state.calls[-1][2]["orig_headers"]
        assert post_orig.names == ["Host", "Connection", "Content-Length", "User-Agent"]
    finally:
        transport.close()


def test_an_explicit_orig_headers_option_is_not_rebuilt(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        explicit = ["X-One", "User-Agent"]
        _submit(transport, NetworkRequest(
            url="https://fixture.test/", timeout=1,
            headers={"User-Agent": "UA", "X-One": "1"},
            options={"orig_headers": explicit},
        )).result(timeout=3)
        assert state.calls[-1][2]["orig_headers"] == explicit
    finally:
        transport.close()


@pytest.mark.parametrize("version,expected", [
    ("HTTP_09", "http/0.9"), ("HTTP_10", "http/1.0"), ("HTTP_11", "http/1.1"),
    ("HTTP_2", "h2"), ("HTTP_3", "h3"),
])
def test_http_versions_map_to_chrome_protocol_names(monkeypatch, version, expected):
    install_fake_wreq(
        monkeypatch, response=lambda url, kwargs: FakeResponse(url, version=version))
    transport = registry.create_transport("wreq")
    try:
        response = _submit(transport, NetworkRequest(url="http://fixture.test/", timeout=1)
                           ).result(timeout=3)
        assert response.http_version == expected
    finally:
        transport.close()


def test_protocol_also_accepts_a_version_with_a_name():
    raw = SimpleNamespace(version=SimpleNamespace(name="HTTP_2"))
    assert WreqTransport._protocol(raw) == "h2"


def _raw_deflate(data):
    compressor = zlib.compressobj(wbits=-zlib.MAX_WBITS)
    return compressor.compress(data) + compressor.flush()


def _compress_zstd(data):
    return zstandard.ZstdCompressor().compress(data)


@pytest.mark.parametrize("encoding,encode", [
    ("gzip", gzip.compress),
    ("deflate", zlib.compress),
    ("br", brotli.compress),
    ("zstd", _compress_zstd),
])
def test_compressed_bodies_keep_headers_and_wire_sizes(monkeypatch, encoding, encode):
    body = b"compressed payload " * 64
    wire = encode(body)
    headers = ((b"Content-Type", b"text/plain"),
               (b"Content-Encoding", encoding.encode()),
               (b"Content-Length", str(len(wire)).encode()))
    install_fake_wreq(monkeypatch, response=lambda url, kwargs: FakeResponse(
        url, version="HTTP_2", headers=headers, body=wire))
    transport = registry.create_transport("wreq")
    try:
        response = _submit(transport, NetworkRequest(
            url="https://fixture.test/", timeout=1)).result(timeout=3)
        assert response.body == body
        assert response.headers["content-encoding"] == encoding
        assert response.headers["content-length"] == str(len(wire))
        assert response.download_size == len(wire)
        assert response.header_size > 0
        assert response.response_size == len(wire) + response.header_size
        assert response.http_version == "h2"
    finally:
        transport.close()


def test_raw_deflate_and_stacked_encodings_are_decoded(monkeypatch):
    body = b"stacked body " * 32
    wire = brotli.compress(_raw_deflate(body))
    headers = ((b"Content-Encoding", b"deflate, br"),
               (b"Content-Length", str(len(wire)).encode()))
    install_fake_wreq(monkeypatch, response=lambda url, kwargs: FakeResponse(
        url, headers=headers, body=wire))
    transport = registry.create_transport("wreq")
    try:
        response = _submit(transport, NetworkRequest(
            url="http://fixture.test/", timeout=1)).result(timeout=3)
        assert response.body == body
        assert response.download_size == len(wire)
    finally:
        transport.close()


def test_an_unknown_content_encoding_is_reported(monkeypatch):
    install_fake_wreq(monkeypatch, response=lambda url, kwargs: FakeResponse(
        url, headers=((b"Content-Encoding", b"snappy"),), body=b"wire"))
    transport = registry.create_transport("wreq")
    try:
        with pytest.raises(LoadFailure, match="unsupported content-encoding"):
            _submit(transport, NetworkRequest(url="http://fixture.test/", timeout=1)
                    ).result(timeout=3)
    finally:
        transport.close()


def test_a_compressed_empty_body_stays_empty(monkeypatch):
    install_fake_wreq(monkeypatch, response=lambda url, kwargs: FakeResponse(
        url, headers=((b"Content-Encoding", b"gzip"),), body=b""))
    transport = registry.create_transport("wreq")
    try:
        response = _submit(transport, NetworkRequest(url="http://fixture.test/", timeout=1)
                           ).result(timeout=3)
        assert response.body == b"" and response.download_size == 0
    finally:
        transport.close()


def test_status_reason_and_empty_body_are_carried(monkeypatch):
    install_fake_wreq(
        monkeypatch,
        response=lambda url, kwargs: FakeResponse(
            url, status=204, reason="No Content", body=b"", headers=()),
    )
    transport = registry.create_transport("wreq")
    try:
        response = _submit(transport, NetworkRequest(url="http://fixture.test/", timeout=1)
                           ).result(timeout=3)
        assert response.status == 204
        assert response.status_text == "No Content"
        assert response.content == b""
        assert response.headers == {}
    finally:
        transport.close()


def test_a_followed_redirect_is_refused(monkeypatch):
    install_fake_wreq(
        monkeypatch,
        response=lambda url, kwargs: FakeResponse(url, history=("http://fixture.test/",)),
    )
    transport = registry.create_transport("wreq")
    try:
        future = _submit(transport, NetworkRequest(url="http://fixture.test/", timeout=1))
        with pytest.raises(LoadFailure, match="followed a redirect"):
            future.result(timeout=3)
    finally:
        transport.close()


def test_an_unsupported_method_fails_before_reaching_wreq(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        future = _submit(transport, NetworkRequest(
            url="http://fixture.test/", method="PROPFIND", timeout=1))
        with pytest.raises(LoadFailure, match="does not support HTTP method"):
            future.result(timeout=3)
        assert state.calls == []
    finally:
        transport.close()


def test_a_stalled_request_reports_the_framework_deadline(monkeypatch):
    install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        future = _submit(transport, NetworkRequest(url="http://fixture.test/hang", timeout=30),
                         remaining=lambda: 0.1)
        with pytest.raises(RequestTimeout):
            future.result(timeout=3)
    finally:
        transport.close()


def test_an_aborted_request_is_reported_as_aborted(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    try:
        handle = RequestHandle()
        future = transport.submit_request(
            NetworkRequest(url="http://fixture.test/hang", timeout=30),
            handle, lambda: None)
        assert _wait_for(lambda: bool(state.calls))
        assert handle.cancel() is True
        with pytest.raises(LoadFailure, match="was aborted"):
            future.result(timeout=3)
        assert state.clients[-1].closed is False
    finally:
        transport.close()


def test_close_cancels_inflight_work_and_closes_the_client(monkeypatch):
    state = install_fake_wreq(monkeypatch)
    transport = registry.create_transport("wreq")
    future = transport.submit_request(
        NetworkRequest(url="http://fixture.test/hang", timeout=30),
        RequestHandle(), lambda: 30)
    assert _wait_for(lambda: bool(state.calls))
    started = time.perf_counter()
    transport.close()
    assert time.perf_counter() - started < 3
    assert isinstance(future.exception(timeout=2), LoadFailure)
    assert state.clients[-1].closed is True
    assert transport.loop.is_closed() and not transport._thread.is_alive()
    with pytest.raises(HostStateError, match="closed"):
        transport.submit_request(NetworkRequest(url="http://fixture.test/"),
                                 RequestHandle(), lambda: None)


def test_the_wreq_transport_reuses_the_shared_async_skeleton():
    from pyv8c.network.async_delivery import AsyncTransport
    assert issubclass(WreqTransport, AsyncTransport)
    assert WreqTransport.submit_request is AsyncTransport.submit_request
    assert WreqTransport.close is AsyncTransport.close
