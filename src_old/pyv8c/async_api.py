"""异步入口。操作在协程启动后提交，属性直接读取。"""

import asyncio
import inspect
from asyncio import run
from os import PathLike
from typing import Any, Awaitable, Callable, Self, TypeVar

from . import _pyv8c as native
from .network import Request, Response
from .web_api_overrides import WebAPIOverrides

__all__ = ["Browser", "Profile", "Page", "run"]
type Environment = dict[str, dict[str, Any]]
type Hook = Callable[[Request], Response | None]
T = TypeVar("T")


def _deliver(future: asyncio.Future[Any], value: Any, error: BaseException | None) -> None:
    if future.done():
        return
    if error is None:
        future.set_result(value)
    else:
        future.set_exception(error)


async def _wait_operation(operation: native.OperationHandle[T]) -> T:
    return await operation._subscribe()


async def _create(factory: Callable[..., T], **kwargs: Any) -> T:
    # 取消等待时仍须收回已交给线程创建的资源。
    task = asyncio.create_task(asyncio.to_thread(factory, **kwargs))
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        resource = await task
        await asyncio.to_thread(resource.close)
        raise


class _Closable:
    _native: native.Browser | native.Profile | native.Page

    async def close(self) -> None:
        await asyncio.shield(asyncio.to_thread(self._native.close))


class _Owner(_Closable):
    _native: native.Browser | native.Profile

    def _init_lifecycle(self) -> None:
        self._condition = asyncio.Condition()
        self._active_operations = 0
        self._closing = False
        self._close_task: asyncio.Task[None] | None = None

    async def _enter_operation(self) -> None:
        async with self._condition:
            if self._closing:
                raise RuntimeError(f"{type(self).__name__} is closing or closed")
            self._active_operations += 1

    async def _leave_operation(self) -> None:
        async with self._condition:
            self._active_operations -= 1
            if self._active_operations == 0:
                self._condition.notify_all()

    async def _run_operation(self, operation: Callable[[], Awaitable[T]]) -> T:
        await self._enter_operation()
        try:
            return await operation()
        finally:
            await self._leave_operation()

    async def _close_owner(self, close_native: Callable[[], Any]) -> None:
        async with self._condition:
            if self._close_task is None:
                self._closing = True
                self._close_task = asyncio.create_task(self._close_when_idle(close_native))
            task = self._close_task
        await asyncio.shield(task)

    async def _close_when_idle(self, close_native: Callable[[], Any]) -> None:
        async with self._condition:
            await self._condition.wait_for(lambda: self._active_operations == 0)
        if inspect.iscoroutinefunction(close_native):
            await close_native()
        else:
            await asyncio.to_thread(close_native)

    async def close(self) -> None:
        await self._close_owner(self._native.close)

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(self, *exc: object) -> None:
        await self.close()

    @property
    def environment(self) -> Environment:
        return self._native.environment


class Browser(_Owner):
    def __init__(
        self,
        *,
        idl_path: str | PathLike[str] | None = None,
        environment: str | PathLike[str] | Environment | None = None,
    ) -> None:
        self._native = native.Browser(idl_path=idl_path, environment=environment)
        self._init_lifecycle()
        self._default: Profile | None = None
        self._default_lock = asyncio.Lock()

    @property
    def idl_version(self) -> str:
        return self._native.idl_version

    async def new_profile(
        self,
        *,
        environment: str | PathLike[str] | Environment | None = None,
        loader: Hook | None = None,
        interceptor: Hook | None = None,
    ) -> Profile:
        return await self._run_operation(
            lambda: self._new_profile(environment, loader, interceptor)
        )

    async def _new_profile(
        self,
        environment: str | PathLike[str] | Environment | None,
        loader: Hook | None,
        interceptor: Hook | None,
    ) -> Profile:
        profile = await _create(
            self._native.new_profile,
            environment=environment,
            loader=loader,
            interceptor=interceptor,
        )
        return Profile(self, profile)

    async def new_page(self) -> Page:
        return await self._run_operation(self._new_page)

    async def _new_page(self) -> Page:
        async with self._default_lock:
            if self._default is None:
                self._default = await self._new_profile(None, None, None)
            profile = self._default
        # This call is already covered by Browser._run_operation. Do not
        # re-enter the Browser gate: close() may have started meanwhile.
        return await profile._create_page()


class Profile(_Owner):
    def __init__(self, browser: Browser, profile: native.Profile) -> None:
        self.browser = browser
        self._native = profile
        self._init_lifecycle()

    async def close(self) -> None:
        await self._close_owner(self._close_profile)

    async def _close_profile(self) -> None:
        async with self.browser._default_lock:
            if self.browser._default is self:
                self.browser._default = None
        try:
            await self.browser._enter_operation()
        except RuntimeError:
            # Browser.close() owns the session teardown once it has started.
            return
        try:
            await asyncio.to_thread(self._native.close)
        finally:
            await self.browser._leave_operation()

    @property
    def web_api_overrides(self) -> WebAPIOverrides:
        return self._native.web_api_overrides

    async def new_page(self) -> Page:
        return await self.browser._run_operation(self._create_page)

    async def _create_page(self) -> Page:
        # Both callers already hold the Browser reservation.
        await self._enter_operation()
        try:
            return Page(self, await _create(self._native.new_page))
        finally:
            await self._leave_operation()


class Page(_Closable):
    def __init__(self, profile: Profile, page: native.Page) -> None:
        self.profile = profile
        self._native = page

    async def goto(self, url: str, timeout: float = 30) -> str:
        return await self._native._navigate(url, timeout)._subscribe()

    async def evaluate(self, source: str, timeout: float | None = 30) -> str:
        return await self._native.submit(source, timeout)._subscribe()

    async def request(
        self,
        url: str,
        *,
        method: str = "GET",
        headers: list[tuple[str, str]] | None = None,
        body: bytes | None = None,
        cors_origin: str | None = None,
        credentials: str = "include",
        timeout: float | None = 30,
    ) -> Response:
        return await self._native.submit_request(
            url,
            method=method,
            headers=headers,
            body=body,
            cors_origin=cors_origin,
            credentials=credentials,
            timeout=timeout,
        )._subscribe()

    async def replace_document(self) -> int:
        return await asyncio.to_thread(self._native.replace_document)
