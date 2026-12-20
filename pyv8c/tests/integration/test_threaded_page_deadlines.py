"""A threaded page must apply the caller's budget on the V8 owner, too."""

import asyncio
import threading

import pytest

from pyv8c import pyv8
from pyv8c.async_api import Browser
from pyv8c.foundation.host_errors import HostStateError, RealmBusyError


@pytest.fixture
async def threaded_page():
    async with Browser(real_network=False, threaded_pages=True, cache=False,
                       stub_logging="off") as browser:
        yield browser.new_page()


async def test_async_timeout_stops_running_script(threaded_page):
    # Keep the loop finite even on a broken build. A timed-out script must not
    # reach the write or delay the next command until its own loop finishes.
    with pytest.raises((RealmBusyError, pyv8.JavaScriptTerminated)):
        await threaded_page.evaluate_async("""
            const end = Date.now() + 500;
            while (Date.now() < end) {}
            globalThis.lateWrite = true;
        """, timeout=0.05)
    assert await threaded_page.evaluate_async("globalThis.lateWrite !== true", timeout=2)


async def test_cancelling_running_evaluation_leaves_page_usable(threaded_page):
    started = threading.Event()
    threaded_page.executor.call(threaded_page.v8_context.expose, started=started.set)
    task = asyncio.create_task(threaded_page.evaluate_async("""
        started();
        const end = Date.now() + 500;
        while (Date.now() < end) {}
        globalThis.lateWrite = true;
    """, timeout=None))
    assert await asyncio.to_thread(started.wait, 2)
    task.cancel()
    with pytest.raises(asyncio.CancelledError):
        await task
    assert await threaded_page.evaluate_async("globalThis.lateWrite !== true", timeout=2)


async def test_threaded_close_interrupts_active_background_script(threaded_page):
    started, finished = threading.Event(), threading.Event()
    threaded_page.executor.call(threaded_page.v8_context.expose,
                                started=started.set, finished=finished.set)
    await threaded_page.evaluate_async("""
        setTimeout(() => {
            started();
            const end = Date.now() + 500;
            while (Date.now() < end) {}
            finished();
        }, 0);
    """)
    assert await asyncio.to_thread(started.wait, 2)
    await threaded_page.close()
    assert not finished.is_set()
    assert threaded_page.execution_group.closed
    assert not threaded_page.execution_group._stopped_operations


@pytest.mark.parametrize("cancel", [False, True])
async def test_goto_can_stop_waiting_while_the_driver_is_busy(threaded_page, cancel):
    started, release, ran_to_end = threading.Event(), threading.Event(), threading.Event()

    def busy():
        started.set()
        if not release.wait(2):
            ran_to_end.set()

    # Loading has begun, but only the waiting coroutine can unblock the driver.
    def loader(url, request):
        if url.endswith("/first"):
            threaded_page.executor.post(busy)
        return "<title>Offline</title>"

    threaded_page.resource_loader = loader
    task = asyncio.create_task(threaded_page.goto(
        "https://offline.test/first", timeout=None if cancel else 0.2))
    try:
        assert await asyncio.to_thread(started.wait, 1)
        if cancel:
            task.cancel()
        with pytest.raises(asyncio.CancelledError if cancel else HostStateError):
            await task
        assert not ran_to_end.is_set()
    finally:
        release.set()
    await threaded_page.goto("https://offline.test/next", timeout=2)
    assert await threaded_page.evaluate_async("location.pathname") == "/next"


@pytest.mark.parametrize("cancel", [False, True])
async def test_abandoned_queued_evaluation_never_runs(threaded_page, cancel):
    started, release = threading.Event(), threading.Event()

    def hold_driver():
        started.set()
        release.wait(3)

    assert threaded_page.executor.post(hold_driver)
    try:
        assert await asyncio.to_thread(started.wait, 2)
        task = asyncio.create_task(threaded_page.evaluate_async(
            "globalThis.staleWrite = true", timeout=None if cancel else 0.03))
        await asyncio.sleep(0)  # Let the command reach the driver's queue.
        if cancel:
            task.cancel()
        with pytest.raises(asyncio.CancelledError if cancel else RealmBusyError):
            await task
        assert not threaded_page.execution_group.executor.has_pending_for({threaded_page.executor})
    finally:
        release.set()
    assert await threaded_page.evaluate_async("globalThis.staleWrite !== true")


async def test_async_call_budget_and_callback_exception(threaded_page):
    remaining = threaded_page.executor.remaining_budget
    assert 0 < await threaded_page._call_async(remaining, timeout=2) <= 2
    assert await threaded_page._call_async(remaining, timeout=None) is None
    error = TimeoutError("raised by callback")

    def fail():
        raise error

    with pytest.raises(TimeoutError) as caught:
        await threaded_page._call_async(fail, timeout=2)
    assert caught.value is error


@pytest.mark.parametrize("timeout", [-1, float("inf"), float("nan")])
async def test_invalid_async_timeout_rejected_before_submit(threaded_page, timeout):
    with pytest.raises(ValueError):
        await threaded_page.evaluate_async("globalThis.invalidWrite = true", timeout=timeout)
    assert await threaded_page.evaluate_async("globalThis.invalidWrite !== true")
