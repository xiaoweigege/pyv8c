"""Keeping the GIL across a run of callbacks (pyv8/src/gil_sticky.cpp).

A page thread may hold on to the GIL between callbacks that come close together, and
a window that only runs script may start out holding it.  Both are bounded: whatever
a thread keeps, another Python thread must get the GIL back within a few slices, or
ten pages in a process starve each other and the caller's own loop.
"""
import asyncio
import threading
import time
from urllib.parse import urlsplit

import pytest


def require_pyv8():
    return pytest.importorskip("pyv8c.pyv8", reason="native pyv8 extension is not importable")


def offline_loader(url, request):
    kind = "text/javascript" if urlsplit(str(url)).path.endswith(".js") else "text/html"
    return {"status": 200, "url": str(url), "body": "", "headers": {"content-type": kind}}


async def open_browser(**options):
    require_pyv8()
    from pyv8c.async_api import Browser

    return await Browser(resource_loader=offline_loader, stub_logging="off", cache=False,
                         gpu_enabled=False, **options).__aenter__()


@pytest.fixture
def keeping():
    """Keeping on at the production setting, restored afterwards.

    Whether a given call ends up keeping the GIL depends on what the page's driver was
    waiting in when the call arrived, so these tests state the bound that holds either
    way -- no other thread waits long -- rather than that keeping happened.
    """
    pyv8 = require_pyv8()
    previous = pyv8._pyv8.gil_keeping(200, 3)
    try:
        yield pyv8._pyv8.gil_keeping
    finally:
        pyv8._pyv8.gil_keeping(*previous)


def test_the_setting_reads_back_and_restores():
    pyv8 = require_pyv8()
    previous = pyv8._pyv8.gil_keeping()
    try:
        assert pyv8._pyv8.gil_keeping(150, 4) == previous
        assert pyv8._pyv8.gil_keeping() == (150.0, 4.0)
        # Reading does not change it.
        assert pyv8._pyv8.gil_keeping() == (150.0, 4.0)
    finally:
        pyv8._pyv8.gil_keeping(*previous)


def _longest_wait_while(run):
    """The longest this thread went without the GIL while *run* worked on another thread."""
    done = threading.Event()
    result = {}

    def work():
        try:
            result["value"] = run()
        finally:
            done.set()

    worker = threading.Thread(target=work)
    longest = 0.0
    worker.start()
    last = time.perf_counter()
    while not done.is_set():
        now = time.perf_counter()
        longest = max(longest, now - last)
        last = now
    worker.join()
    return longest, result.get("value")


# A burst of callbacks into Python (``document.body`` has no native variant), so the
# page thread keeps the GIL, then script that never calls
# back again: only the watcher can make it let go.
_CALLBACKS_THEN_SPIN = """(() => {
    let sum = 0;
    for (let i = 0; i < 2000; i++) sum += document.body ? 1 : 0;
    const start = Date.now();
    while (Date.now() - start < 400) {}
    return sum;
})()"""

# No callback at all: a lazy window starts out keeping the GIL.
_SPIN = """(() => { const start = Date.now(); while (Date.now() - start < 400) {} return 7; })()"""


@pytest.mark.parametrize("script, expected", [(_CALLBACKS_THEN_SPIN, 2000), (_SPIN, 7)])
async def test_a_page_that_stops_calling_back_lets_other_threads_run(keeping, script, expected):
    browser = await open_browser(threaded_pages=True)
    try:
        page = browser.new_profile().new_page()
        longest, value = await asyncio.to_thread(_longest_wait_while, lambda: page.evaluate(script))
        assert value == expected
        # Script runs 400ms; a thread kept past its slice would hold the GIL for all of it.
        assert longest < 0.1, f"another thread waited {longest * 1000:.0f}ms for the GIL"
    finally:
        await browser.close()


async def test_pages_that_call_back_in_a_loop_get_their_own_answers(keeping):
    browser = await open_browser(threaded_pages=True)
    try:
        pages = [browser.new_profile().new_page() for _ in range(4)]
        for index, page in enumerate(pages):
            page.evaluate(f"window.__mark = {index}")
        script = """(() => {
            let text = '';
            for (let i = 0; i < 3000; i++) text = atob(btoa('page' + window.__mark));
            return text + ':' + document.documentElement.nodeName;
        })()"""
        answers = await asyncio.gather(*(page.evaluate_async(script) for page in pages))
        assert answers == [f"page{index}:HTML" for index in range(len(pages))]
    finally:
        await browser.close()
