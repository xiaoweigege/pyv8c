"""Synchronous Python façade for the minimal wheel."""

from __future__ import annotations

import json
import threading
import weakref
from os import PathLike
from pathlib import Path
from typing import Self, Unpack

from . import _pyv8c
from .network import Hook, Request, RequestOptions, Response, _bind
from .operation import OperationHandle
from .web_api_overrides import WebAPIOverrides

__all__ = [
    "OperationHandle",
    "Browser",
    "Profile",
    "Page",
    "Request",
    "Response",
    "WebAPIOverrides",
]
_browsers: weakref.WeakSet[Browser] = weakref.WeakSet()
_lock = threading.RLock()


def _closed(owner: str) -> _pyv8c.NativeError:
    error = _pyv8c.NativeError(f"{owner} is closed")
    error.status = 4
    return error


def _close_all(items):
    failure = None
    for item in items:
        try:
            item.close()
        except _pyv8c.NativeError as error:
            failure = failure or error
    if failure is not None:
        raise failure


def _shutdown() -> None:
    with _lock:
        _close_all(list(_browsers))
        _pyv8c.shutdown()


type Environment = dict[str, dict[str, object]]
type Input = str | PathLike[str] | Environment | None


def _input(value: Input) -> str | None:
    if value is None:
        return None
    if isinstance(value, dict):
        return json.dumps(value, allow_nan=False)
    return Path(value).read_text(encoding="utf-8")


class Browser:
    def __init__(self, *, idl_path: str | PathLike[str] | None = None, environment: Input = None):
        _pyv8c.guard()
        default = Path(__file__).parent / "idl" / "idl.zip"
        raw = (default if idl_path is None else Path(idl_path)).read_bytes()
        self._idl = _pyv8c.FrozenIdl(raw)
        self._version = self._idl.version
        self._overrides = _input(environment)
        self._environment = _pyv8c.Environment(self._version, self._overrides)
        self._default: Profile | None = None
        self._profiles: weakref.WeakSet[Profile] = weakref.WeakSet()
        self._closed = False
        self._lock = threading.RLock()
        with _lock:
            _browsers.add(self)

    @property
    def idl_version(self) -> str:
        return self._version

    @property
    def environment(self) -> Environment:
        return json.loads(self._environment.json)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    def new_profile(
        self,
        *,
        environment: Input = None,
        loader: Hook | None = None,
        interceptor: Hook | None = None,
    ) -> Profile:
        _pyv8c.guard()
        with self._lock:
            if self._closed:
                raise _closed("Browser")
            profile = Profile(self, environment, loader=loader, interceptor=interceptor)
            self._profiles.add(profile)
            return profile

    def new_page(self) -> Page:
        _pyv8c.guard()
        with self._lock:
            if self._default is None or self._default._closed:
                self._default = self.new_profile()
            profile = self._default
        return profile.new_page()

    def close(self) -> None:
        _pyv8c.guard()
        with self._lock:
            self._closed = True
            _close_all(list(self._profiles))
            self._default = None


class Profile:
    def __init__(
        self,
        browser: Browser,
        environment: Input = None,
        *,
        loader: Hook | None = None,
        interceptor: Hook | None = None,
    ):
        self.browser = browser
        self._environment = (
            browser._environment
            if environment is None
            else _pyv8c.Environment(browser.idl_version, browser._overrides, _input(environment))
        )
        self._lock = threading.RLock()
        self._network: _pyv8c.Network | None
        if hasattr(_pyv8c, "Network"):
            self._hooks = (_bind(interceptor), _bind(loader))
            self._network = _pyv8c.Network(
                self._environment, *(weakref.proxy(fn) if fn else None for fn in self._hooks)
            )
        elif interceptor is not None or loader is not None:
            raise _pyv8c.NativeError("Network support was not built into this wheel")
        else:
            self._network = None
        self.web_api_overrides = WebAPIOverrides(self)
        self._closed = False
        self._pages: weakref.WeakSet[Page] = weakref.WeakSet()

    def _apply_override_environment(self, environment: _pyv8c.Environment) -> None:
        network = None
        if self._network is not None:
            interceptor, loader = self._hooks
            network = _pyv8c.Network(
                environment,
                weakref.proxy(interceptor) if interceptor else None,
                weakref.proxy(loader) if loader else None,
            )
            self._network.close()
        self._environment = environment
        if network is not None:
            self._network = network

    @property
    def environment(self) -> Environment:
        return json.loads(self._environment.json)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    def new_page(self) -> Page:
        _pyv8c.guard()
        with self._lock:
            if self._closed:
                raise _closed("Profile")
            page = Page(self)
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
        with self._lock:
            self._closed = True
            pages = list(self._pages)
            for page in pages:
                page._page.request_close()
            try:
                _close_all(pages)
            finally:
                if self._network is not None:
                    self._network.close()
                    self._network = None
                    self._hooks = (None, None)
                self.web_api_overrides._close()


class Page:
    def __init__(self, profile: Profile):
        self.profile = profile
        self._page = _pyv8c.NativePage(
            profile.browser._idl,
            profile._environment.json,
            profile.web_api_overrides._snapshot(),
        )

    def goto(self, url: str, timeout: float = 30) -> str:
        network = self._network()
        return self._page.goto(network, url, timeout)

    def _navigate(self, url: str, timeout: float) -> OperationHandle[str]:
        network = self._network()
        return OperationHandle(self, self._page.submit_navigation(network, url, timeout))

    def _network(self):
        network = self.profile._network
        if self.profile._closed:
            raise _closed("Profile")
        if network is None:
            raise _pyv8c.NativeError("Network support was not built into this wheel")
        return network

    def evaluate(self, source: str, timeout: float | None = 30) -> str:
        return self._page.evaluate(source, timeout)

    def submit(self, source: str, timeout: float | None = 30) -> OperationHandle[str]:
        return OperationHandle(self, self._page.submit(source, timeout))

    def replace_document(self) -> int:
        self._network()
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
        network = self._network()
        request = Request(url, method, tuple(headers or ()), b"" if body is None else body)
        return network, request, timeout

    def request(self, url: str, **kwargs: Unpack[RequestOptions]) -> Response:
        return self._response(*self._page.request(*self._request(url, **kwargs)))

    def submit_request(
        self, url: str, **kwargs: Unpack[RequestOptions]
    ) -> OperationHandle[Response]:
        op = self._page.submit_request(*self._request(url, **kwargs))
        return OperationHandle(self, op, self._response)

    def close(self) -> None:
        self._page.close()
        with self.profile._lock:
            self.profile._pages.discard(self)
