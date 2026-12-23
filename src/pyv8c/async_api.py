"""Async wrappers. Closing must be possible even when every caller is waiting on JS."""

import asyncio
import threading
from asyncio import run
from concurrent.futures import Future, ThreadPoolExecutor
from functools import partial
from os import PathLike
from typing import Any, Coroutine, Self, Unpack

from . import _pyv8c, sync_api
from .logging import (
    JsonValue,
    LogConfig,
    LogError,
    LogLevel,
    LogReceipt,
    LogStats,
    _deadline,
    _record,
    _source,
)
from .logging import (
    Logs as _Logs,
)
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
)
from .operation import OperationHandle
from .trace import (
    TraceBatch,
    TraceConfig,
    TraceEvent,
    TraceGroup,
    TraceReport,
    _drain,
    _report,
    _report_command,
    _toggle,
)
from .web_api_overrides import WebAPIOverrides

__all__ = [
    "Browser",
    "Profile",
    "Page",
    "run",
    "Request",
    "Response",
    "Transport",
    "TLSOptions",
    "CipherSuites",
    "WebAPIOverrides",
    "TraceBatch",
    "TraceConfig",
    "TraceEvent",
    "TraceGroup",
    "TraceReport",
    "LogConfig",
    "LogReceipt",
    "LogStats",
    "LogError",
    "Logs",
]

# Never schedule a close behind the default executor's jobs. Submitting before
# returning the awaitable also makes cancellation of its first waiter harmless.
_closers = ThreadPoolExecutor(max_workers=4, thread_name_prefix="pyv8c-close")
_log_workers = ThreadPoolExecutor(max_workers=4, thread_name_prefix="pyv8c-log")

# A cancelled waiter must not let an in-flight callback delivery be collected.
_finishing_traces: set[asyncio.Task[TraceBatch]] = set()


def _trace_finished(task: asyncio.Task[TraceBatch]) -> None:
    _finishing_traces.discard(task)
    if not task.cancelled():
        task.exception()


async def _wait_closed(future):
    await asyncio.shield(asyncio.wrap_future(future))


async def _wait_log(future):
    try:
        return await asyncio.shield(future)
    except asyncio.CancelledError:

        def consume(done):
            if not done.cancelled():
                done.exception()

        future.add_done_callback(consume)
        raise


class Logs:
    """Asynchronous façade for the Browser's shared publication writer."""

    def __init__(self, logs: _Logs):
        self._logs = logs

    async def _ready(self) -> None:
        """Await writer handshake without blocking the event-loop thread."""
        await _wait_log(asyncio.wrap_future(self._logs._opening))

    async def write(
        self,
        event: str,
        *,
        message: str = "",
        level: LogLevel = "INFO",
        fields: dict[str, JsonValue] | None = None,
        timeout: float = 30,
    ) -> LogReceipt:
        _pyv8c.guard()
        end = _deadline(timeout)
        record = _record(event, message, level, fields)
        source = _source(2)
        future = asyncio.get_running_loop().run_in_executor(
            _log_workers,
            partial(self._logs._write, record, source, end),
        )
        return await _wait_log(future)

    async def flush(self, *, timeout: float = 30) -> int:
        _pyv8c.guard()
        end = _deadline(timeout)
        future = asyncio.get_running_loop().run_in_executor(
            _log_workers, partial(self._logs._flush, end)
        )
        return await _wait_log(future)

    async def stats(self) -> LogStats:
        _pyv8c.guard()
        future = asyncio.get_running_loop().run_in_executor(_log_workers, self._logs.stats)
        return await _wait_log(future)


class _Closable[T: sync_api.Browser | sync_api.Profile | sync_api.Page]:
    def __init__(self, native: T):
        self._native = native
        self._lock = threading.Lock()
        self._closing: Future[None] | None = None

    def close(self) -> Coroutine[Any, Any, None]:
        _pyv8c.guard()
        with self._lock:
            if self._closing is None or (
                self._closing.done() and self._closing.exception() is not None
            ):
                self._closing = _closers.submit(self._native.close)
            return _wait_closed(self._closing)

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(self, exc_type, exc, tb) -> bool:
        try:
            await self.close()
        except BaseException as close_error:
            if exc is None:
                raise
            exc.add_note(f"close failed: {close_error}")
        return False


async def _create(factory, **kwargs):
    _pyv8c.guard()
    work = asyncio.get_running_loop().run_in_executor(None, partial(factory, **kwargs))
    try:
        return await asyncio.shield(work)
    except asyncio.CancelledError:

        def release(done):
            if not done.cancelled() and done.exception() is None:
                _closers.submit(done.result().close)

        work.add_done_callback(release)
        raise


class Browser(_Closable[sync_api.Browser]):
    def __init__(
        self,
        *,
        idl_path: str | PathLike[str] | None = None,
        environment: sync_api.Input = None,
        transport: TransportInput = None,
        trace: bool | TraceConfig = False,
        log: LogConfig | None = None,
    ):
        super().__init__(
            sync_api.Browser(
                idl_path=idl_path,
                environment=environment,
                transport=transport,
                trace=trace,
                log=log,
                _log_executor=_log_workers,
            )
        )
        self._logs = None if self._native.logs is None else Logs(self._native.logs)
        self._default: Profile | None = None

    @property
    def logs(self) -> Logs | None:
        return self._logs

    async def __aenter__(self) -> Self:
        if self._logs is not None:
            await self._logs._ready()
        return self

    @property
    def idl_version(self) -> str:
        return self._native.idl_version

    @property
    def transport_capabilities(self) -> TransportCapabilities | None:
        return self._native.transport_capabilities

    @property
    def environment(self) -> sync_api.Environment:
        return self._native.environment

    @property
    def transport(self) -> Transport | None:
        return self._native.transport

    async def new_profile(
        self,
        *,
        environment: sync_api.Input = None,
        transport: TransportInput = None,
        loader: Hook | None = None,
        interceptor: Hook | None = None,
        trace: bool | TraceConfig | None = None,
    ) -> Profile:
        profile = await _create(
            self._native.new_profile,
            environment=environment,
            transport=transport,
            loader=loader,
            interceptor=interceptor,
            trace=trace,
        )
        return Profile(self, profile)

    async def new_page(self, *, trace: bool | TraceConfig | None = None) -> Page:
        page = await _create(self._native.new_page, trace=trace)
        if self._default is None or self._default._native is not page.profile:
            self._default = Profile(self, page.profile)
        return Page(self._default, page)


class Profile(_Closable[sync_api.Profile]):
    def __init__(self, browser: Browser, profile: sync_api.Profile):
        super().__init__(profile)
        self.browser = browser

    @property
    def environment(self) -> sync_api.Environment:
        return self._native.environment

    @property
    def transport(self) -> Transport | None:
        return self._native.transport

    @property
    def web_api_overrides(self) -> WebAPIOverrides:
        return self._native.web_api_overrides

    async def new_page(self, *, trace: bool | TraceConfig | None = None) -> Page:
        return Page(self, await _create(self._native.new_page, trace=trace))


class Page(_Closable[sync_api.Page]):
    def __init__(self, profile: Profile, page: sync_api.Page):
        super().__init__(page)
        self.profile = profile

    async def evaluate(
        self, source: str, timeout: float | None = 30, *, filename: str | None = None
    ) -> str:
        _pyv8c.guard()
        return await self._native.submit(source, timeout, filename=filename)._owned_wait()

    def _submit_trace(self, command: str) -> OperationHandle[str]:
        _pyv8c.guard()
        self._native._trace_used = True
        op = self._native._page.submit_trace(command)
        return OperationHandle(self._native, op)

    async def set_trace(self, enabled: bool) -> None:
        await self._submit_trace(_toggle(enabled))._owned_wait()

    async def trace_report(self, *, limit: int | None = 50) -> TraceReport:
        """Summarize buffered events without consuming them or calling the observer."""
        return _report(await self._submit_trace(_report_command(limit))._owned_wait())

    async def read_trace(self) -> TraceBatch:
        operation = self._submit_trace('{"op":"drain"}')
        config = self._native._trace
        if config is None or config.callback is None:
            return _drain(await operation._owned_wait(), config)

        # A drain consumes the native buffer. Finish delivering the consumed
        # batch even if the caller stops waiting between submission and return.
        async def deliver() -> TraceBatch:
            return _drain(await operation.wait(), config)

        task = asyncio.create_task(deliver())
        _finishing_traces.add(task)
        task.add_done_callback(_trace_finished)
        # wait() leaves the task running on cancellation. Unlike shield(), it
        # doesn't also report a later owner error to the loop on Python 3.15.
        await asyncio.wait((task,))
        return task.result()

    async def flush_trace(self) -> TraceBatch:
        return await self.read_trace()

    async def goto(self, url: str, timeout: float = 30) -> str:
        _pyv8c.guard()
        return await self._native._navigate(url, timeout)._owned_wait()

    async def request(self, url: str, **kwargs: Unpack[RequestOptions]) -> Response:
        _pyv8c.guard()
        return await self._native.submit_request(url, **kwargs)._owned_wait()

    async def replace_document(self) -> int:
        _pyv8c.guard()
        return await asyncio.to_thread(self._native.replace_document)
