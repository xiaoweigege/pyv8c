"""Cancellable wreq bridge on the shared async delivery."""
import gzip
import importlib
import sys
import time
import zlib
from datetime import timedelta
from math import ceil

from ..foundation.host_errors import LoadFailure
from .async_delivery import AsyncTransport
from .models import (
    NetworkRequest,
    NetworkResponse,
    NetworkUnavailableError,
)
from .proxy import PROXY_OPTION
from .registry import signature_option_keys

_EXTRA_KWARGS = (
    "emulation", "version", "gzip", "brotli", "deflate", "zstd",
    "interface", "local_address", "local_addresses", "default_headers",
    "orig_headers",
)

_TIMEOUT_OPTIONS = ("timeout", "connect_timeout", "read_timeout")

_DECOMPRESSION_OPTIONS = ("gzip", "brotli", "deflate", "zstd")

_PROTOCOL_NAMES = {
    "HTTP_09": "http/0.9", "HTTP_10": "http/1.0", "HTTP_11": "http/1.1",
    "HTTP_2": "h2", "HTTP_3": "h3",
}

_VERSION_LABELS = {
    "HTTP_09": "HTTP/0.9", "HTTP_10": "HTTP/1.0", "HTTP_11": "HTTP/1.1",
    "HTTP_2": "HTTP/2", "HTTP_3": "HTTP/3",
}


def _version_name(raw):
    """wreq's Version has no ``name``; its repr is ``Version.HTTP_2``."""
    version = getattr(raw, "version", None)
    name = getattr(version, "name", None)
    if isinstance(name, str) and name:
        return name
    return str(version or "").rsplit(".", 1)[-1]


def _decode_body(body, encoding):
    """Decode the wire body Chromium expects after a Content-Encoding."""
    if not body or not encoding:
        return body
    tokens = [token.strip().lower() for token in encoding.split(",") if token.strip()]
    for token in reversed(tokens):
        if token == "identity":
            continue
        if token in ("gzip", "x-gzip"):
            body = gzip.decompress(body)
        elif token == "deflate":
            try:
                body = zlib.decompress(body)
            except zlib.error:
                body = zlib.decompress(body, -zlib.MAX_WBITS)
        elif token == "br":
            import brotli
            body = brotli.decompress(body)
        elif token == "zstd":
            import zstandard
            decompressor = zstandard.ZstdDecompressor().decompressobj()
            body = decompressor.decompress(body) + decompressor.flush()
        else:
            raise LoadFailure(f"unsupported content-encoding {token!r}")
    return body


def _text(value):
    """Header names and values arrive as memoryviews of bytes."""
    if isinstance(value, (bytes, bytearray, memoryview)):
        return bytes(value).decode("latin-1")
    return str(value)


def _timeout_delta(seconds):
    """wreq takes timedeltas; give it a millisecond more than the framework budget."""
    return timedelta(milliseconds=ceil(seconds * 1000) + 1)


def _wreq_module():
    try:
        return importlib.import_module("wreq")
    except ImportError as exc:
        raise NetworkUnavailableError(
            "http_engine='wreq' requires the 'wreq' package"
        ) from exc


def _wreq_client_type(module):
    client_type = getattr(module, "Client", None)
    if client_type is None:
        raise NetworkUnavailableError("installed wreq does not expose Client")
    return client_type


def _default_emulation(module):
    """The newest Chrome profile wreq ships, on this host, without its headers.

    The TLS and HTTP/2 settings follow the profile; the request headers stay the
    framework's own, or wreq's preset would put another Chrome version's
    sec-ch-ua beside the page's.
    """
    profile_type = getattr(module, "Profile", None)
    platform_type = getattr(module, "Platform", None)
    emulation_type = getattr(module, "Emulation", None)
    if profile_type is None or platform_type is None or emulation_type is None:
        return None
    names = [name for name in dir(profile_type)
             if name.startswith("Chrome") and name[6:].isdigit()]
    platform_name = {"win32": "Windows", "darwin": "MacOS"}.get(sys.platform, "Linux")
    platform = getattr(platform_type, platform_name, None)
    if not names or platform is None:
        return None
    newest = max(names, key=lambda name: int(name[6:]))
    return emulation_type(
        profile=getattr(profile_type, newest),
        platform=platform,
        http2=True,
        headers=False,
    )


class WreqTransport(AsyncTransport):
    """HTTP transport backed by one wreq ``Client``."""

    #: wreq exposes no pool size; match curl_cffi's default connection budget.
    http_concurrency = 10

    bridge_option_keys = frozenset({PROXY_OPTION})

    @classmethod
    def accepted_option_keys(cls) -> frozenset[str] | None:
        client_keys = signature_option_keys(_wreq_client_type(_wreq_module()))
        if client_keys is None:
            return None
        return client_keys | cls.bridge_option_keys

    def __init__(self, *, options=None):
        options = dict(options or {})
        self.proxy = options.pop(PROXY_OPTION, None)
        super().__init__(options=options, loop_name="pyv8c-wreq-loop")

    def _open_session(self):
        module = _wreq_module()
        client_type = _wreq_client_type(module)
        self.wreq = module
        options = dict(self.options)
        if self.proxy is not None:
            if self.proxy == "":
                options["no_proxy"] = True
            else:
                options["proxies"] = [module.Proxy.all(self.proxy)]
        elif "proxies" not in options:
            # wreq otherwise reads the environment and system proxy by itself.
            options.setdefault("no_proxy", True)
        if "emulation" not in options:
            emulation = _default_emulation(module)
            if emulation is not None:
                options["emulation"] = emulation
        for name in _TIMEOUT_OPTIONS:
            value = options.get(name)
            if isinstance(value, (int, float)) and not isinstance(value, bool):
                options[name] = timedelta(seconds=float(value))
        # Decode in the bridge so Content-Encoding, Content-Length and wire sizes survive.
        for name in _DECOMPRESSION_OPTIONS:
            options.setdefault(name, False)
        try:
            self.session = client_type(**options)
        except TypeError as exc:
            raise TypeError(
                f"http_options was refused by the wreq Client: {exc}"
            ) from exc

    def _orig_headers(self, headers, *, has_body):
        """Chrome's HTTP/1 casing and order for the transport-filled headers.

        ``OrigHeaderMap`` preserves the pseudo-header order chosen by the
        emulation on HTTP/2, ignores ``Host`` there, and emits
        ``Content-Length`` only for requests that carry a body.
        """
        names = list(headers)
        lower = {name.lower() for name in names}
        host = next((name for name in names if name.lower() == "host"), "Host")
        connection = next((name for name in names if name.lower() == "connection"), None)
        content_length = next(
            (name for name in names if name.lower() == "content-length"),
            "Content-Length",
        )
        ordered = [host]
        if connection is not None:
            ordered.append(connection)
        if has_body or "content-length" in lower:
            ordered.append(content_length)
        ordered.extend(name for name in names
                       if name.lower() not in {"host", "connection", "content-length"})
        return self.wreq.OrigHeaderMap(ordered)

    def _request_kwargs(self, request):
        """The one set of wreq keywords for every request."""
        options = request.options or {}
        kwargs = {}
        for name in _EXTRA_KWARGS:
            if options.get(name) is not None:
                kwargs[name] = options[name]
        headers = dict(request.headers)
        kwargs["headers"] = headers
        if kwargs.get("orig_headers") is None:
            kwargs["orig_headers"] = self._orig_headers(
                headers, has_body=request.body is not None)
        kwargs["redirect"] = self.wreq.Policy.none()
        # A fresh empty jar per request keeps the Profile's CookieJar the only store.
        kwargs["cookie_provider"] = self.wreq.Jar()
        if request.body is not None:
            kwargs["body"] = request.body
        if request.timeout is not None:
            kwargs["timeout"] = _timeout_delta(request.timeout)
        return kwargs

    async def _single_call(self, request: NetworkRequest) -> NetworkResponse:
        method_name = str(request.method).upper()
        method = getattr(self.wreq.Method, method_name, None)
        if method is None:
            raise ValueError(f"wreq does not support HTTP method {method_name!r}")
        kwargs = self._request_kwargs(request)
        started = time.perf_counter()
        async with self.session.request(method, request.url, **kwargs) as raw:
            raw_body = bytes(await raw.bytes())
            elapsed = time.perf_counter() - started
            headers = self._headers(raw)
            body = _decode_body(raw_body, headers.get("content-encoding", ""))
            response = self._response(raw, request.url, headers, raw_body, body, elapsed)
        if response.redirected:
            raise NetworkUnavailableError("wreq followed a redirect despite Policy.none()")
        return response

    @staticmethod
    def _headers(raw):
        """Response headers with lower-case names and every Set-Cookie kept."""
        headers = getattr(raw, "headers", None)
        if headers is None:
            return {}
        collected: dict[str, list[str]] = {}
        for key, value in headers:
            collected.setdefault(_text(key).lower(), []).append(_text(value))
        return {name: values if name == "set-cookie" else ", ".join(values)
                for name, values in collected.items()}

    @staticmethod
    def _reason(raw):
        """wreq formats a StatusCode as ``"200 OK"``."""
        _, _, reason = str(raw.status).partition(" ")
        return reason

    @staticmethod
    def _protocol(raw):
        """The ALPN protocol name Chrome prints for wreq's HTTP version."""
        return _PROTOCOL_NAMES.get(_version_name(raw), "")

    @staticmethod
    def _header_size(raw):
        """The status line and header bytes libcurl reports as ``header_size``."""
        status = str(getattr(raw, "status", ""))
        label = _VERSION_LABELS.get(_version_name(raw), "HTTP/1.1")
        size = len(label) + 1 + len(status) + 2
        headers = getattr(raw, "headers", None)
        if headers is not None:
            for key, value in headers:
                size += len(_text(key)) + len(_text(value)) + 4
        return size

    @classmethod
    def _response(cls, raw, url, headers, raw_body, body, elapsed):
        download_size = len(raw_body)
        header_size = cls._header_size(raw)
        return NetworkResponse(
            str(getattr(raw, "url", None) or url),
            int(raw.status.as_int()),
            cls._reason(raw),
            headers,
            body,
            bool(getattr(raw, "history", ())),
            "basic",
            float(elapsed),
            download_size=download_size,
            header_size=header_size,
            response_size=download_size + header_size,
            http_version=cls._protocol(raw),
        )

    async def _close_session(self):
        self.session.close()


__all__ = ["WreqTransport"]
