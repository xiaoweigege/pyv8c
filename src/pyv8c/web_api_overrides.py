"""按 Profile 配置现有 Web API 成员的扩展行为。"""

from __future__ import annotations

import json
from typing import TYPE_CHECKING, Any, Callable, Literal, TypeVar, overload

if TYPE_CHECKING:
    from ._pyv8c import Profile as NativeProfile

Callback = Callable[..., Any]
C = TypeVar("C", bound=Callback)


class WebAPIOverrides:
    """在创建首个页面前配置当前 Profile 的未实现成员。"""

    __slots__ = ("_profile",)

    _profile: NativeProfile

    def __init__(self, profile: NativeProfile) -> None:
        self._profile = profile

    def configure(self, values: dict[str, object]) -> None:
        if not isinstance(values, dict) or not all(isinstance(key, str) for key in values):
            raise TypeError("需要以 Interface.member 为键的字典")
        self._profile._web_api_overrides("configure", json.dumps(values, allow_nan=False))

    def _register(
        self,
        action: Literal["getter", "setter", "method"],
        interface: str,
        member: str,
        callback: C | None,
    ) -> C | Callable[[C], C]:
        def register(function: C) -> C:
            self._profile._web_api_overrides(action, f"{interface}.{member}", function)
            return function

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
        return json.loads(self._profile._web_api_overrides("reset" if reset else "diagnostics", ""))
