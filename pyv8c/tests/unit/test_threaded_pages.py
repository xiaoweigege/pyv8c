"""Pages on their own driver threads overlap JavaScript."""

import asyncio
import time

import pytest

pytest.importorskip("pyv8c.pyv8", reason="threaded pages require the native V8 extension")

from pyv8c.async_api import Browser
from pyv8c.foundation.executor import RealmExecutor


async def test_threaded_pages_overlap_javascript():
    async with Browser(real_network=False, stub_logging="off", cache=False,
                       threaded_pages=True) as browser:
        profile = await browser.new_profile_async()
        pages = [profile.new_page(), profile.new_page()]
        for index, page in enumerate(pages):
            assert isinstance(page.execution_group.executor, RealmExecutor)
            await page.set_content(
                "<body></body>", url=f"https://thread{index}.test/", wait_until="commit")
        script = "const start = performance.now(); while (performance.now() - start < 200);"
        started = time.perf_counter()
        await asyncio.gather(*(page.evaluate_async(script) for page in pages))
        elapsed = time.perf_counter() - started
    # One thread would spend about 400ms. Two drivers should stay near 200ms.
    assert elapsed < 0.35


async def test_threaded_page_retires_child_frames_on_its_driver():
    """Replacing a document retires its frames on the page driver, then close does too."""
    async with Browser(real_network=False, stub_logging="off", cache=False,
                       threaded_pages=True) as browser:
        profile = await browser.new_profile_async()
        page = profile.new_page()
        await page.set_content(
            "<iframe srcdoc='<body>child</body>'></iframe>",
            url="https://frames.test/first", wait_until="commit")
        await page.set_content(
            "<body>next</body>", url="https://frames.test/next", wait_until="commit")
        assert page.url == "https://frames.test/next"


class _SlowHttpClose:
    """Stand-in for curl_cffi close_http: Python teardown that holds the GIL."""

    def close(self):
        end = time.perf_counter() + 0.3
        while time.perf_counter() < end:
            pass


async def test_parked_browser_close_http_does_not_stack_on_remaining_page():
    """page.close then park, so a finished Browser's close_http waits for the rest.

    Browser B injects a 300ms GIL-holding close. Without park that close would run
    while A still delivers a 200ms timer. With park, A's elapsed stays near 200ms.
    """
    remaining = 2
    all_parked = asyncio.Event()

    async def arrive():
        nonlocal remaining
        remaining -= 1
        if remaining <= 0:
            all_parked.set()
        await all_parked.wait()

    options = dict(real_network=False, stub_logging="off", cache=False, threaded_pages=True)

    async def one(work):
        parked = False

        async def park():
            nonlocal parked
            parked = True
            await arrive()

        try:
            return await work(park)
        finally:
            if not parked:
                await arrive()

    async def run_a(park):
        page = None
        async with Browser(**options) as browser:
            try:
                page = (await browser.new_profile_async()).new_page()
                await page.set_content("<body></body>", url="https://a.test/", wait_until="commit")
                await page.evaluate_async("void setTimeout(() => { globalThis.__done = true }, 200)")
                started = time.perf_counter()
                while not await page.evaluate_async("globalThis.__done === true"):
                    await asyncio.sleep(0.01)
                return time.perf_counter() - started
            finally:
                if page is not None:
                    try:
                        await page.close()
                    except Exception:
                        pass
                await park()

    async def run_b(park):
        page = None
        async with Browser(**options) as browser:
            try:
                profile = await browser.new_profile_async()
                page = profile.new_page()
                await page.set_content("<body></body>", url="https://b.test/", wait_until="commit")
                profile.network_backend = _SlowHttpClose()
            finally:
                if page is not None:
                    try:
                        await page.close()
                    except Exception:
                        pass
                await park()

    a_elapsed, _ = await asyncio.gather(one(run_a), one(run_b))
    assert 0.15 <= a_elapsed < 0.35
