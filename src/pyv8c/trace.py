"""Web API trace selection and streaming analysis of JSONL logs."""

import json
import zlib
from collections.abc import Sequence
from dataclasses import dataclass, replace
from os import PathLike
from typing import Literal

_Filter = str | Sequence[str]


@dataclass(frozen=True, slots=True, kw_only=True)
class TraceConfig:
    mode: Literal["bindings", "deep"] = "bindings"
    enabled: bool = True
    scripts: _Filter = ()
    interfaces: _Filter = ()
    events: _Filter = ()
    routes: _Filter = ()
    max_string_length: int = 4096
    record_calls: bool = False

    def __post_init__(self):
        if self.mode not in ("bindings", "deep"):
            raise ValueError("mode must be 'bindings' or 'deep'")
        if type(self.enabled) is not bool or type(self.record_calls) is not bool:
            raise TypeError("enabled and record_calls must be bool")
        if type(self.max_string_length) is not int or not 1 <= self.max_string_length <= 65536:
            raise ValueError("max_string_length must be an integer in [1, 65536]")
        for key in ("scripts", "interfaces", "events", "routes"):
            values = getattr(self, key)
            if isinstance(values, str):
                values = (values,)
            elif isinstance(values, Sequence):
                values = tuple(values)
            else:
                raise TypeError(f"{key} must be a string or sequence of strings")
            if any(not isinstance(item, str) or not item or "\0" in item for item in values):
                raise ValueError(f"{key} must contain non-empty strings without NUL")
            object.__setattr__(self, key, values)

    def _command(self) -> str:
        return json.dumps(
            {
                "op": "configure",
                "mode": self.mode,
                "enabled": self.enabled,
                "scripts": self.scripts,
                "interfaces": self.interfaces,
                "events": self.events,
                "routes": self.routes,
                "max_string_length": self.max_string_length,
                "record_calls": self.record_calls,
            }
        )


@dataclass(frozen=True, slots=True)
class TraceReport:
    total: int
    unimplemented: int
    exceptions: int
    probes: int


class TraceReader:
    """Reads validated Trace events from a JSONL Browser log without buffering the file."""

    def __init__(self, path: str | PathLike[str]):
        self.path = path

    def events(self, **filters):
        with open(self.path, "rb") as stream:
            for line_number, line in enumerate(stream, 1):
                try:
                    marker = line.rfind(b',"crc":')
                    if marker < 0 or not line.endswith(b"}\n"):
                        raise ValueError("missing CRC trailer")
                    row = json.loads(line)
                    if zlib.crc32(line[:marker]) & 0xFFFFFFFF != row.get("crc"):
                        raise ValueError("CRC mismatch")
                    event = row["event"]
                    if event.get("name") != "web_api.trace":
                        continue
                    fields = event["fields"]
                    if all(fields.get(key) == value for key, value in filters.items()):
                        yield fields
                except (ValueError, KeyError, TypeError) as error:
                    raise ValueError(f"Invalid JSONL log at line {line_number}") from error

    def report(self, **filters) -> TraceReport:
        total = unimplemented = exceptions = probes = 0
        for event in self.events(**filters):
            total += 1
            unimplemented += event.get("route") in ("unimplemented", "unimplemented_promise")
            exceptions += event.get("outcome") == "throw"
            probes += event.get("outcome") == "probe"
        return TraceReport(total, unimplemented, exceptions, probes)


def _resolve(trace: bool | TraceConfig | None, parent: TraceConfig | None = None):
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
