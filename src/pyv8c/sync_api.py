"""Synchronous Python façade for the minimal wheel."""

from __future__ import annotations

import json
import threading
import weakref
from concurrent.futures import Executor
from enum import Enum, auto
from os import PathLike
from pathlib import Path
from typing import Self, Unpack

from . import _pyv8c
from .logging import LogBackpressureError, LogConfig, LogError, LogReceipt, Logs, LogStats
from .network import (
    CipherSuites,
    Hook,
    Request,
    RequestOptions,
    Response,
    TLSOptions,
    Transport,
    TransportCapabilities,
    TransportInput,
    _bind,
)
from .operation import OperationHandle
from .trace import TraceConfig, TraceReader, TraceReport, _resolve, _toggle
from .web_api_overrides import WebAPIOverrides

__all__ = [
    "OperationHandle",
    "Browser",
    "Profile",
    "Page",
    "Request",
    "Response",
    "Transport",
    "TLSOptions",
    "CipherSuites",
    "WebAPIOverrides",
    "TraceConfig",
    "TraceReader",
    "TraceReport",
    "LogConfig",
    "Logs",
    "LogError",
    "LogBackpressureError",
    "LogReceipt",
    "LogStats",
]
_browsers: weakref.WeakSet[Browser] = weakref.WeakSet()
_lock = threading.RLock()


def _closed(owner: str) -> _pyv8c.NativeError:
    error = _pyv8c.NativeError(f"{owner} is closed")
    error.status = 4
    return error


class _State(Enum):
    OPEN = auto()
    CLOSING = auto()
    CLOSED = auto()


def _attempt_all(actions):
    failure = None
    for action in actions:
        try:
            action()
        except BaseException as error:
            if failure is None:
                failure = error
            else:
                failure.add_note(f"Additional close failure: {error}")
    if failure is not None:
        raise failure


def _close_all(items):
    _attempt_all(item.close for item in items)


def _shutdown() -> None:
    with _lock:
        browsers = list(_browsers)
    _close_all(browsers)
    _pyv8c.shutdown()


type Environment = dict[str, dict[str, object]]
type Input = str | PathLike[str] | Environment | None


def _input(value: Input | TransportInput) -> str | None:
    if value is None:
        return None
    if isinstance(value, dict):
        return json.dumps(value, allow_nan=False)
    return Path(value).read_text(encoding="utf-8")


def _transport(
    value: TransportInput,
    base: _pyv8c.Transport | None = None,
    profiles: str | None = None,
) -> _pyv8c.Transport | None:
    if value is None and base is not None:
        return base
    if hasattr(_pyv8c, "Transport"):
        return _pyv8c.Transport(_input(value), base, profiles)
    if value is not None:
        raise _pyv8c.NativeError("Network support was not built into this wheel")
    return None


def _lifecycle(browser, name: str, **fields) -> None:
    if browser._logs is not None and browser._state is not _State.CLOSED:
        browser._logs._automatic(name, **fields)


class Browser:
    def __init__(
        self,
        *,
        idl_path: str | PathLike[str] | None = None,
        tls_profiles_path: str | PathLike[str] | None = None,
        environment: Input = None,
        transport: TransportInput = None,
        trace: bool | TraceConfig = False,
        log: LogConfig | None = None,
        _log_executor: Executor | None = None,
    ):
        _pyv8c.guard()
        self._trace = _resolve(trace)
        tls_profiles = (
            Path(__file__).with_name("tls_profiles.json")
            if tls_profiles_path is None
            else Path(tls_profiles_path)
        ).read_text(encoding="utf-8")
        self._transport = _transport(transport, profiles=tls_profiles)
        default = Path(__file__).parent / "idl" / "idl.zip"
        raw = (default if idl_path is None else Path(idl_path)).read_bytes()
        self._idl = _pyv8c.FrozenIdl(raw)
        self._version = self._idl.version
        self._overrides = _input(environment)
        self._environment = _pyv8c.Environment(self._version, self._overrides)
        self._default: Profile | None = None
        self._profiles: weakref.WeakSet[Profile] | set[Profile] = weakref.WeakSet()
        self._state = _State.OPEN
        self._closing = threading.Lock()
        self._lock = threading.RLock()
        if self._trace is not None and log is None:
            log = LogConfig(console=True)
        self._log_executor = _log_executor
        self._logs = None if log is None else Logs(log, _log_executor)
        with _lock:
            _browsers.add(self)

    def _ensure_trace_logging(self) -> None:
        if self._logs is None:
            with self._lock:
                if self._state is not _State.OPEN:
                    raise _closed("Browser")
                if self._logs is None:
                    self._logs = Logs(LogConfig(console=True), self._log_executor)

    @property
    def idl_version(self) -> str:
        return self._version

    @property
    def logs(self) -> Logs | None:
        return self._logs

    @property
    def transport_capabilities(self) -> TransportCapabilities | None:
        return None if self._transport is None else json.loads(self._transport.capabilities())

    @property
    def environment(self) -> Environment:
        return json.loads(self._environment.json)

    @property
    def transport(self) -> Transport | None:
        return None if self._transport is None else json.loads(self._transport.json)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, exc_type, exc, tb) -> bool:
        try:
            self.close()
        except BaseException as close_error:
            if exc is None:
                raise
            exc.add_note(f"Browser close failed: {close_error}")
        return False

    def new_profile(
        self,
        *,
        environment: Input = None,
        transport: TransportInput = None,
        loader: Hook | None = None,
        interceptor: Hook | None = None,
        trace: bool | TraceConfig | None = None,
    ) -> Profile:
        _pyv8c.guard()
        with self._lock:
            if self._state is not _State.OPEN:
                raise _closed("Browser")
            profile = Profile(
                self,
                environment,
                transport=transport,
                loader=loader,
                interceptor=interceptor,
                trace=trace,
            )
            self._profiles.add(profile)
        return profile

    def new_page(self, *, trace: bool | TraceConfig | None = None) -> Page:
        _pyv8c.guard()
        with self._lock:
            if self._state is not _State.OPEN:
                raise _closed("Browser")
            if self._default is None or self._default._state is not _State.OPEN:
                self._default = self.new_profile()
            profile = self._default
        return profile.new_page(trace=trace)

    def close(self) -> None:
        _pyv8c.guard()
        with self._closing:
            with self._lock:
                if self._state is _State.CLOSED:
                    return
                self._state = _State.CLOSING
                # Retain children across a failed join. Never wait for a Profile
                # under the Browser lock: trace startup can take it in reverse.
                self._profiles = set(self._profiles)
            _lifecycle(self, "browser.closing", profiles=len(self._profiles))
            try:
                _close_all(self._profiles)
            except BaseException:
                _lifecycle(self, "browser.close.incomplete")
                raise
            _lifecycle(self, "browser.resources.closed")
            if self._logs is not None:
                self._logs._close()
            with self._lock:
                self._profiles.clear()
                self._default = None
                self._state = _State.CLOSED


class Profile:
    def __init__(
        self,
        browser: Browser,
        environment: Input = None,
        *,
        transport: TransportInput = None,
        loader: Hook | None = None,
        interceptor: Hook | None = None,
        trace: bool | TraceConfig | None = None,
    ):
        self.browser = browser
        self._trace = _resolve(trace, browser._trace)
        if self._trace is not None:
            browser._ensure_trace_logging()
        self._transport = _transport(transport, browser._transport)
        self._environment = (
            browser._environment
            if environment is None
            else _pyv8c.Environment(browser.idl_version, browser._overrides, _input(environment))
        )
        self._lock = threading.RLock()
        self._network: _pyv8c.Network | None
        if self._transport is not None:
            self._hooks = (_bind(interceptor), _bind(loader))
            self._network = self._make_network(self._environment)
        elif interceptor is not None or loader is not None:
            raise _pyv8c.NativeError("Network support was not built into this wheel")
        else:
            self._network = None
        self.web_api_overrides = WebAPIOverrides(self)
        self._state = _State.OPEN
        self._closing = threading.Lock()
        self._pages: weakref.WeakSet[Page] | set[Page] = weakref.WeakSet()

    @property
    def _closed(self) -> bool:
        return self._state is not _State.OPEN or self.browser._state is not _State.OPEN

    def _make_network(self, environment: _pyv8c.Environment) -> _pyv8c.Network:
        assert self._transport is not None
        return _pyv8c.Network(
            environment,
            self._transport,
            *(weakref.proxy(fn) if fn else None for fn in self._hooks),
            logs=None if self.browser._logs is None else self.browser._logs._native,
        )

    def _apply_override_environment(
        self, environment: _pyv8c.Environment, headers_changed: bool
    ) -> None:
        if headers_changed and self._network is not None:
            network = self._make_network(environment)
            self._network.close()
            self._network = network
        self._environment = environment

    @property
    def environment(self) -> Environment:
        return json.loads(self._environment.json)

    @property
    def transport(self) -> Transport | None:
        return None if self._transport is None else json.loads(self._transport.json)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, exc_type, exc, tb) -> bool:
        try:
            self.close()
        except BaseException as close_error:
            if exc is None:
                raise
            exc.add_note(f"Profile close failed: {close_error}")
        return False

    def new_page(self, *, trace: bool | TraceConfig | None = None) -> Page:
        _pyv8c.guard()
        with self._lock:
            if self._closed:
                raise _closed("Profile")
            page = Page(self, trace=trace)
            self._pages.add(page)
        return page

    def _active_pages(self):
        _pyv8c.guard()
        with self._lock:
            if self._closed:
                raise _closed("Profile")
            return list(self._pages)

    def close(self) -> None:
        _pyv8c.guard()
        with self._closing:
            with self._lock:
                if self._state is _State.CLOSED:
                    return
                self._state = _State.CLOSING
                self._pages = set(self._pages)
                pages = list(self._pages)
            _lifecycle(self.browser, "profile.closing", python_object=id(self), pages=len(pages))
            actions = [page._page.request_close for page in pages]
            if self._network is not None:
                actions.append(self._network.close)
            actions.extend(page.close for page in pages)
            try:
                _attempt_all(actions)
            except BaseException:
                _lifecycle(self.browser, "profile.close.incomplete", python_object=id(self))
                raise
            with self._lock:
                self._network = None
                self._hooks = (None, None)
                self.web_api_overrides._close()
                self._state = _State.CLOSED
            _lifecycle(self.browser, "profile.closed", python_object=id(self))


class Page:
    def __init__(self, profile: Profile, *, trace: bool | TraceConfig | None = None):
        self.profile = profile
        self._trace = _resolve(trace, profile._trace)
        if self._trace is not None:
            profile.browser._ensure_trace_logging()
        self._page = _pyv8c.NativePage(
            profile.browser._idl,
            profile._environment,
            profile.web_api_overrides._snapshot(),
            profile._network,
            self._trace._command() if self._trace is not None else None,
            profile.browser._logs._native if profile.browser._logs is not None else None,
        )

    @property
    def trace(self) -> bool:
        return json.loads(self._page.trace('{"op":"enabled"}'))

    @trace.setter
    def trace(self, enabled: bool) -> None:
        self.set_trace(enabled)

    def set_trace(self, enabled: bool) -> None:
        if enabled and self.profile.browser._logs is None:
            raise RuntimeError(
                "enable Trace through Browser(trace=True) or configure Browser(log=...) before creating the Page"
            )
        self._page.trace(_toggle(enabled))

    def goto(self, url: str, timeout: float = 30) -> str:
        self._check_network()
        return self._page.goto(url, timeout)

    def _navigate(self, url: str, timeout: float) -> OperationHandle[str]:
        self._check_network()
        return OperationHandle(self, self._page.submit_navigation(url, timeout))

    def _check_network(self) -> None:
        if self.profile._closed:
            raise _closed("Profile")
        if self.profile._network is None:
            raise _pyv8c.NativeError("Network support was not built into this wheel")

    def evaluate(
        self, source: str, timeout: float | None = 30, *, filename: str | None = None
    ) -> str:
        return self._page.evaluate(source, timeout, filename)

    def submit(
        self, source: str, timeout: float | None = 30, *, filename: str | None = None
    ) -> OperationHandle[str]:
        return OperationHandle(self, self._page.submit(source, timeout, filename))

    def replace_document(self) -> int:
        self._check_network()
        return self._page.replace_document()

    @staticmethod
    def _response(status, data, fields, final) -> Response:
        return Response(
            status, bytes(data), tuple((name, bytes(value)) for name, value in fields), final
        )

    def _request(
        self,
        url: str,
        *,
        method: str = "GET",
        headers: list[tuple[str, str]] | None = None,
        body: bytes | None = None,
        cors_origin: str | None = None,
        credentials: str = "include",
        timeout: float = 30,
    ):
        if cors_origin is not None or credentials != "include":
            raise NotImplementedError("CORS and custom credentials modes are not available")
        self._check_network()
        request = Request(url, method, tuple(headers or ()), b"" if body is None else body)
        return request, timeout

    def request(self, url: str, **kwargs: Unpack[RequestOptions]) -> Response:
        return self._response(*self._page.request(*self._request(url, **kwargs)))

    def submit_request(
        self, url: str, **kwargs: Unpack[RequestOptions]
    ) -> OperationHandle[Response]:
        op = self._page.submit_request(*self._request(url, **kwargs))
        return OperationHandle(self, op, self._response)

    def close(self) -> None:
        _lifecycle(self.profile.browser, "page.closing", python_object=id(self))
        try:
            self._page.close()
        except BaseException:
            _lifecycle(self.profile.browser, "page.close.incomplete", python_object=id(self))
            raise
        _lifecycle(self.profile.browser, "page.closed", python_object=id(self))
        with self.profile._lock:
            self.profile._pages.discard(self)
