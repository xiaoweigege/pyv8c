"""Explicit Profile-local Web API extensions stored until the first Realm."""

import json
import threading
import weakref
from collections import Counter
from collections.abc import Callable
from typing import Any, TypeVar, overload

from . import _pyv8c

C = TypeVar("C", bound=Callable[..., Any])


class WebAPIOverrides:
    def __init__(self, profile):
        self._profile = weakref.ref(profile)
        self._lock = threading.Lock()
        self._entries = {}
        self._frozen = False

    def _add(self, batch):
        profile = self._profile()
        if profile is None:
            raise _pyv8c.NativeError("Profile is closed")
        with profile._lock, self._lock:
            if profile._closed or self._frozen:
                raise _pyv8c.NativeError("Configure Web API overrides before creating a page")
            for key in batch:
                if key in self._entries:
                    raise _pyv8c.NativeError(f"duplicate override: {key[0]}.{key[1]} ({key[2]})")
            staged = {**self._entries, **batch}
            entries = [(*key, value, fn) for key, (value, fn) in staged.items()]
            environment = profile._environment.with_overrides(profile.browser._idl, entries)
            if environment is not None:
                profile._apply_override_environment(*environment)
            self._entries = staged

    def _snapshot(self):
        with self._lock:
            self._frozen = True
            # Keep callback cycles visible to Python GC. The Profile owns the callable.
            return [
                (*key, value, weakref.proxy(fn) if fn else None)
                for key, (value, fn) in self._entries.items()
            ]

    def _close(self):
        with self._lock:
            self._frozen = True
            self._entries.clear()

    @staticmethod
    def _key(interface, member, action):
        if not all(
            isinstance(name, str) and name and "." not in name and "\0" not in name
            for name in (interface, member)
        ):
            raise ValueError("Expected Interface.member")
        return interface, member, action

    def configure(self, values: dict[str, object]) -> None:
        if not isinstance(values, dict) or not all(isinstance(name, str) for name in values):
            raise TypeError("Expected a dictionary keyed by Interface.member")
        batch = {}
        for name, value in values.items():
            interface, _, member = name.partition(".")
            key = self._key(interface, member, "getter")
            if value is not None and not isinstance(value, (bool, int, float, str, list, tuple)):
                raise TypeError("Expected a JSON override value")
            batch[key] = (json.dumps(value, allow_nan=False), None)
        self._add(batch)

    def _register(self, action, interface, member, callback):
        key = self._key(interface, member, action)

        def register(fn):
            if not callable(fn):
                raise TypeError("Expected a callable")

            def invoke(encoded):
                result = json.dumps(fn(*json.loads(encoded)), allow_nan=False)
                if len(result.encode("utf-8")) > 1024 * 1024:
                    raise ValueError("Web API override result exceeds 1 MiB")
                return result

            self._add({key: (None, invoke)})
            return fn

        return register if callback is None else register(callback)

    @overload
    def getter(self, interface: str, member: str) -> Callable[[C], C]: ...
    @overload
    def getter(self, interface: str, member: str, callback: C) -> C: ...
    def getter(
        self, interface: str, member: str, callback: C | None = None
    ) -> C | Callable[[C], C]:
        return self._register("getter", interface, member, callback)

    @overload
    def setter(self, interface: str, member: str) -> Callable[[C], C]: ...
    @overload
    def setter(self, interface: str, member: str, callback: C) -> C: ...
    def setter(
        self, interface: str, member: str, callback: C | None = None
    ) -> C | Callable[[C], C]:
        return self._register("setter", interface, member, callback)

    @overload
    def method(self, interface: str, member: str) -> Callable[[C], C]: ...
    @overload
    def method(self, interface: str, member: str, callback: C) -> C: ...
    def method(
        self, interface: str, member: str, callback: C | None = None
    ) -> C | Callable[[C], C]:
        return self._register("method", interface, member, callback)

    def diagnostics(self, *, reset: bool = False) -> dict[str, int]:
        profile = self._profile()
        if profile is None:
            raise _pyv8c.NativeError("Profile is closed")
        result: Counter[str] = Counter()
        for page in profile._active_pages():
            result.update(json.loads(page._page.diagnostics(reset)))
        return dict(result)
