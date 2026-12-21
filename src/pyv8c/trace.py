"""Binding diagnostics. Only detached snapshots cross into Python."""

import json
import logging
import threading
from collections.abc import Callable, Sequence
from dataclasses import dataclass, replace
from inspect import iscoroutinefunction
from os import PathLike, fspath
from typing import Literal

type _Filter = str | Sequence[str]
type _Value = str | float | int | bool | None | dict[str, object]


@dataclass(frozen=True, slots=True)
class TraceEvent:
    sequence: int
    timestamp_ns: int
    page_id: int
    realm_id: int
    generation: int
    kind: Literal["get", "set", "method", "construct", "has", "descriptor", "define", "delete"]
    interface: str
    member: str
    route: str
    receiver: dict[str, object] | None
    arguments: tuple[_Value, ...]
    value: _Value
    error: _Value
    script: str | None
    is_construct: bool
    depth: int
    truncated: bool
    outcome: Literal["return", "throw", "probe"]


@dataclass(frozen=True, slots=True)
class TraceBatch:
    """Events and overflow count since the previous drain."""

    events: tuple[TraceEvent, ...]
    dropped: int


@dataclass(frozen=True, slots=True)
class TraceGroup:
    """Matching calls and their first retained example."""

    count: int
    sample: TraceEvent


@dataclass(frozen=True, slots=True)
class TraceReport:
    """Non-consuming snapshot. Totals cover all retained records, even with a group limit."""

    total: int
    dropped: int
    unimplemented: int
    exceptions: int
    probes: int
    group_count: int
    groups: tuple[TraceGroup, ...]


@dataclass(frozen=True, slots=True, kw_only=True)
class TraceConfig:
    """Mode is fixed at page creation. Callbacks run during drain or explicit close."""

    mode: Literal["bindings", "deep"] = "bindings"
    enabled: bool = True
    scripts: _Filter = ()
    interfaces: _Filter = ()
    events: _Filter = ()
    routes: _Filter = ()
    max_string_length: int = 4096
    buffer_size: int = 8192
    output: str | PathLike[str] | None = None
    callback: Callable[[TraceEvent], None] | None = None

    def __post_init__(self):
        if self.mode not in ("bindings", "deep"):
            raise ValueError("mode must be 'bindings' or 'deep'")
        if type(self.enabled) is not bool:
            raise TypeError("enabled must be a bool")
        if self.callback is not None and (
            not callable(self.callback) or iscoroutinefunction(self.callback)
        ):
            raise TypeError("Expected a synchronous trace callback")
        for key, limit in (("max_string_length", 65536), ("buffer_size", 1_000_000)):
            value = getattr(self, key)
            if type(value) is not int or not 1 <= value <= limit:
                raise ValueError(f"{key} must be an integer in [1, {limit}]")
        for key in ("scripts", "interfaces", "events", "routes"):
            values = getattr(self, key)
            if not isinstance(values, Sequence):
                raise TypeError(f"{key} must be a string or sequence of strings")
            values = (values,) if isinstance(values, str) else tuple(values)
            if any(not isinstance(s, str) or not s or "\0" in s for s in values):
                raise ValueError(f"{key} must contain non-empty strings without NUL")
            object.__setattr__(self, key, values)
        if self.output is not None:
            path = fspath(self.output)
            if not isinstance(path, str) or not path or "\0" in path:
                raise ValueError("Expected a non-empty output path without NUL")
            object.__setattr__(self, "output", path)

    def _command(self) -> str:
        return json.dumps(
            dict(
                op="configure",
                mode=self.mode,
                enabled=self.enabled,
                scripts=self.scripts,
                interfaces=self.interfaces,
                events=self.events,
                routes=self.routes,
                buffer_size=self.buffer_size,
                max_string_length=self.max_string_length,
                output=self.output,
                deliver_on_close=self.callback is not None,
            )
        )


def _resolve(
    trace: bool | TraceConfig | None, parent: TraceConfig | None = None
) -> TraceConfig | None:
    if trace is None:
        return parent
    if isinstance(trace, TraceConfig):
        return trace
    if type(trace) is not bool:
        raise TypeError("trace must be a bool or TraceConfig")
    if parent is not None:
        return replace(parent, enabled=trace)
    return TraceConfig() if trace else None


def _toggle(enabled: bool) -> str:
    if type(enabled) is not bool:
        raise TypeError("enabled must be a bool")
    return json.dumps({"op": "set", "enabled": enabled})


_delivery = threading.local()


def _event(data: dict) -> TraceEvent:
    data["arguments"] = tuple(data["arguments"])
    return TraceEvent(**data)


def _report_command(limit: int | None) -> str:
    if limit is not None:
        if type(limit) is not int:
            raise TypeError("limit must be an integer or None")
        if limit < 0:
            raise ValueError("limit must be non-negative")
        # The recorder cannot hold more than a million distinct events.
        limit = min(limit, 1_000_000)
    return json.dumps({"op": "report", "limit": limit})


def _report(raw: str) -> TraceReport:
    data = json.loads(raw)
    data["groups"] = tuple(TraceGroup(g["count"], _event(g["sample"])) for g in data["groups"])
    return TraceReport(**data)


def _drain(raw: str, config: TraceConfig | None) -> TraceBatch:
    data = json.loads(raw)
    events = tuple(map(_event, data["events"]))
    batch = TraceBatch(events, data["dropped"])
    callback = config.callback if config else None
    # Each batch belongs to one page. A callback can legitimately flush or
    # close a sibling, including one that inherited the very same callback.
    active = getattr(_delivery, "active", ())
    if callback is not None and events and events[0].page_id not in active:
        _delivery.active = (*active, events[0].page_id)
        try:
            for event in events:
                try:
                    callback(event)
                except Exception:
                    logging.getLogger(__name__).exception("Trace callback failed")
        finally:
            _delivery.active = active
    return batch
