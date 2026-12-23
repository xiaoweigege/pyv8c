"""Publish complete Browser log records; only flush and close wait for file sync."""

from __future__ import annotations

import json
import math
import sys
import time
from concurrent.futures import Executor, Future
from concurrent.futures import TimeoutError as FutureTimeout
from dataclasses import dataclass
from os import PathLike
from pathlib import Path
from typing import Literal

from . import _pyv8c
from .trace import TraceConfig

type LogLevel = Literal["TRACE", "DEBUG", "INFO", "WARNING", "ERROR"]
type LogFormat = Literal["loguru", "jsonl"]
type JsonValue = bool | int | float | str | list[JsonValue] | dict[str, JsonValue] | None
type _Record = tuple[str, str, str, str]
type _Source = tuple[str, str, int]
_MAX_RECORD_BYTES = 64 * 1024


def _check_level(level: str) -> None:
    if type(level) is not str or level not in {"TRACE", "DEBUG", "INFO", "WARNING", "ERROR"}:
        raise ValueError("unsupported log level")


def _validate_fields(value: object, active: set[int], budget: int) -> int:
    # Bound the walk even when subtrees are shared repeatedly. Rust checks the
    # exact encoded size (including metadata and escaping) before publication.
    budget -= 1
    if budget < 0 or (type(value) is str and len(value) > budget):
        raise ValueError("log record exceeds the 64 KiB limit")
    if value is None or type(value) is bool:
        return budget
    if type(value) is str:
        try:
            return budget - len(value.encode("utf-8"))
        except UnicodeEncodeError as error:
            raise ValueError("log strings must be valid Unicode") from error
    if type(value) is int:
        if not -(1 << 63) <= value < (1 << 64):
            raise ValueError("log integers must fit in a signed or unsigned 64-bit integer")
        return budget
    if type(value) is float:
        if not math.isfinite(value):
            raise ValueError("log fields cannot contain non-finite numbers")
        return budget
    if type(value) not in (list, dict):
        raise TypeError("log fields must contain only JSON values")
    identity = id(value)
    if identity in active:
        raise ValueError("log fields cannot contain cycles")
    if len(active) >= 32:
        raise ValueError("log fields exceed the maximum nesting depth")
    active.add(identity)
    try:
        if type(value) is list:
            for item in value:
                budget = _validate_fields(item, active, budget)
        else:
            for key, item in value.items():
                if type(key) is not str:
                    raise TypeError("log field names must be strings")
                try:
                    key_size = len(key.encode("utf-8"))
                except UnicodeEncodeError as error:
                    raise ValueError("log strings must be valid Unicode") from error
                budget = _validate_fields(item, active, budget - key_size)
    finally:
        active.remove(identity)
    return budget


def _record(
    event: str, message: str, level: LogLevel, fields: dict[str, JsonValue] | None
) -> _Record:
    if type(event) is not str or not event:
        raise ValueError("event must be a non-empty string")
    if type(message) is not str:
        raise TypeError("message must be a string")
    _check_level(level)
    if fields is not None and type(fields) is not dict:
        raise TypeError("fields must be a dictionary with string keys")
    try:
        event_size = len(event.encode("utf-8"))
        message_size = len(message.encode("utf-8"))
    except UnicodeEncodeError as error:
        raise ValueError("log strings must be valid Unicode") from error
    _validate_fields(fields, set(), _MAX_RECORD_BYTES - event_size - message_size)
    try:
        encoded = (
            json.dumps(fields, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
            if fields
            else "{}"
        )
    except UnicodeEncodeError as error:
        raise ValueError("log strings must be valid Unicode") from error
    if len(encoded.encode("utf-8")) > _MAX_RECORD_BYTES - event_size - message_size:
        raise ValueError("log record exceeds the 64 KiB limit")
    return level, event, message, encoded


def _source(depth: int) -> _Source:
    # Read the user's call site before a possible executor handoff, never
    # retaining a frame in a Future or passing it across threads.
    try:
        caller = sys._getframe(depth)
    except ValueError:
        return "-", "-", 0
    module = caller.f_globals.get("__name__")
    return module if type(module) is str else "-", caller.f_code.co_name, caller.f_lineno


def _deadline(timeout: float) -> float:
    if type(timeout) not in (int, float):
        raise TypeError("timeout must be a number")
    try:
        seconds = float(timeout)
    except OverflowError as error:
        raise ValueError("timeout must be finite and positive") from error
    if not math.isfinite(seconds) or seconds <= 0:
        raise ValueError("timeout must be finite and positive")
    return time.monotonic() + seconds


@dataclass(frozen=True, slots=True, kw_only=True)
class LogConfig:
    """One writer per Browser. Level filters automatic records only."""

    output: str | PathLike[str]
    level: LogLevel = "INFO"
    format: LogFormat = "loguru"

    def __post_init__(self) -> None:
        output = Path(self.output)
        if not output.is_absolute() or "\0" in str(output):
            raise ValueError("log output must be an absolute path without NUL")
        _check_level(self.level)
        if type(self.format) is not str or self.format not in {"loguru", "jsonl"}:
            raise ValueError("unsupported log format")
        object.__setattr__(self, "output", output)


@dataclass(frozen=True, slots=True)
class LogReceipt:
    event_id: str
    publish_sequence: int


@dataclass(frozen=True, slots=True)
class LogStats:
    state: Literal["starting", "open", "closing", "closed", "failed"]
    published: int
    written: int
    durable: int
    pending_records: int
    backpressure_count: int
    writer_pid: int
    last_error: str | None


class LogError(_pyv8c.NativeError):
    """published refers to this call. last_sequence is the Browser high-water mark."""

    def __init__(self, error: _pyv8c.NativeError):
        super().__init__(str(error))
        self.stage: str = error.stage
        self.output: str = error.output
        self.published: bool = error.published
        self.system_error: int | None = error.system_error
        self.last_sequence: int = getattr(error, "last_sequence", 0)
        self.written: int = getattr(error, "written", 0)
        self.durable: int = getattr(error, "durable", 0)


class Logs:
    """Thread-safe publication API for a single Browser. Browser owns shutdown."""

    def __init__(
        self, config: LogConfig, trace: TraceConfig | None, executor: Executor | None = None
    ):
        _pyv8c.guard()
        if not isinstance(config, LogConfig):
            raise TypeError("log must be a LogConfig or None")
        self._paths = [Path(config.output)]
        if config.format == "loguru":
            self._paths.append(Path(str(config.output) + ".idx"))
        self.check_trace(trace)
        self._opening: Future[_pyv8c.NativeLogs]
        if executor is None:
            self._opening = Future()
            self._opening.set_result(self._open(config))
        else:
            self._opening = executor.submit(self._open, config)

    @staticmethod
    def _open(config: LogConfig) -> _pyv8c.NativeLogs:
        writer = Path(__file__).with_name("pyv8c-log-writer.exe")
        try:
            return _pyv8c.NativeLogs(str(writer), str(config.output), config.format, config.level)
        except _pyv8c.NativeError as error:
            raise LogError(error) from error

    def check_trace(self, trace: TraceConfig | None) -> None:
        if trace is not None and trace.output is not None:
            output = Path(trace.output).resolve()
            for path in self._paths:
                if output == path.resolve() or (
                    output.exists() and path.exists() and output.samefile(path)
                ):
                    raise ValueError("Trace and Browser logs must use different files")

    @property
    def _native(self) -> _pyv8c.NativeLogs:
        return self._opening.result()

    def _native_until(self, end: float) -> _pyv8c.NativeLogs:
        remaining = end - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("log operation timed out before writer startup")
        try:
            return self._opening.result(timeout=remaining)
        except FutureTimeout as error:
            raise TimeoutError("log operation timed out during writer startup") from error

    def write(
        self,
        event: str,
        *,
        message: str = "",
        level: LogLevel = "INFO",
        fields: dict[str, JsonValue] | None = None,
        timeout: float = 30,
    ) -> LogReceipt:
        """Return when the writer can read the record, without waiting for disk."""
        _pyv8c.guard()
        end = _deadline(timeout)
        record = _record(event, message, level, fields)
        return self._write(record, _source(2), end)

    def _write(self, record: _Record, source: _Source, end: float) -> LogReceipt:
        native = self._native_until(end)
        remaining = end - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("log publication timed out before IPC")
        try:
            return LogReceipt(*native.write(record, source, remaining))
        except _pyv8c.NativeError as error:
            raise LogError(error) from error

    def flush(self, *, timeout: float = 30) -> int:
        """Synchronize this Browser's already published records; return their sequence."""
        _pyv8c.guard()
        return self._flush(_deadline(timeout))

    def _flush(self, end: float) -> int:
        native = self._native_until(end)
        remaining = end - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("log flush timed out before IPC")
        try:
            return native.flush(remaining)
        except _pyv8c.NativeError as error:
            raise LogError(error) from error

    def stats(self) -> LogStats:
        _pyv8c.guard()
        native = self._native
        try:
            return LogStats(*native.stats())
        except _pyv8c.NativeError as error:
            raise LogError(error) from error

    def _close(self) -> None:
        # result() joins a pending asynchronous startup and preserves its error.
        # Browser close calls this after releasing its locks.
        try:
            native = self._native
        except LogError:
            # A failed asynchronous startup has no writer to close. The
            # startup waiter already receives the original error.
            return
        try:
            native.close()
        except _pyv8c.NativeError as error:
            raise LogError(error) from error
