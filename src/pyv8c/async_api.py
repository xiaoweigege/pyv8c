"""Async wrappers. Closing must be possible even when every caller is waiting on JS."""

import asyncio
import threading
from asyncio import run
from concurrent.futures import Future, ThreadPoolExecutor
from functools import partial
from os import PathLike
from typing import Any, Coroutine, Self, Unpack

from . import _pyv8c, sync_api
from .network import Hook, Request, RequestOptions, Response
from .web_api_overrides import WebAPIOverrides

__all__ = ["Browser", "Profile", "Page", "run", "Request", "Response", "WebAPIOverrides"]

# Never schedule a close behind the default executor's jobs. Submitting before
# returning the awaitable also makes cancellation of its first waiter harmless.
_closers = ThreadPoolExecutor(max_workers=4, thread_name_prefix="pyv8c-close")


async def _wait_closed(future):
    await asyncio.shield(asyncio.wrap_future(future))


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

    async def __aexit__(self, *exc: object) -> None:
        await self.close()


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
        self, *, idl_path: str | PathLike[str] | None = None, environment: sync_api.Input = None
    ):
        super().__init__(sync_api.Browser(idl_path=idl_path, environment=environment))
        self._default: Profile | None = None

    @property
    def idl_version(self) -> str:
        return self._native.idl_version

    @property
    def environment(self) -> sync_api.Environment:
        return self._native.environment

    async def new_profile(
        self,
        *,
        environment: sync_api.Input = None,
        loader: Hook | None = None,
        interceptor: Hook | None = None,
    ) -> Profile:
        profile = await _create(
            self._native.new_profile,
            environment=environment,
            loader=loader,
            interceptor=interceptor,
        )
        return Profile(self, profile)

    async def new_page(self) -> Page:
        page = await _create(self._native.new_page)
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
    def web_api_overrides(self) -> WebAPIOverrides:
        return self._native.web_api_overrides

    async def new_page(self) -> Page:
        return Page(self, await _create(self._native.new_page))


class Page(_Closable[sync_api.Page]):
    def __init__(self, profile: Profile, page: sync_api.Page):
        super().__init__(page)
        self.profile = profile

    async def evaluate(self, source: str, timeout: float | None = 30) -> str:
        _pyv8c.guard()
        return await self._native.submit(source, timeout)._owned_wait()

    async def goto(self, url: str, timeout: float = 30) -> str:
        _pyv8c.guard()
        return await self._native._navigate(url, timeout)._owned_wait()

    async def request(self, url: str, **kwargs: Unpack[RequestOptions]) -> Response:
        _pyv8c.guard()
        return await self._native.submit_request(url, **kwargs)._owned_wait()

    async def replace_document(self) -> int:
        _pyv8c.guard()
        return await asyncio.to_thread(self._native.replace_document)
