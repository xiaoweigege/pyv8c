import asyncio
import concurrent.futures
import gc
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import weakref
from pathlib import Path

from pyv8c import (
    Browser,
    NativeError,
    Response,
    _pyv8c,
    async_api,
)


def pending():
    return _pyv8c.pending_async(_pyv8c._state)


class PyO3Boundary(unittest.TestCase):
    def test_native_classes_and_gil(self):
        self.assertEqual(Browser.__module__, "pyv8c._pyv8c")
        self.assertNotIn("pyv8c._ffi", sys.modules)
        import sysconfig

        self.assertEqual(
            sys._is_gil_enabled(), not bool(sysconfig.get_config_var("Py_GIL_DISABLED"))
        )

    def test_browser_cycles_are_collectible(self):
        gc.collect()
        before = sum(type(obj) is Browser for obj in gc.get_objects())
        for _ in range(4):
            browser = Browser()
            browser.new_page()
        del browser
        gc.collect()
        self.assertEqual(sum(type(obj) is Browser for obj in gc.get_objects()), before)

        for _ in range(4):
            browser = Browser()
            profile = browser.new_profile()

            def title_callback(owner=browser):
                return owner.idl_version

            profile.web_api_overrides.getter("Document", "title", title_callback)
            profile.new_page()
        del browser, profile, title_callback
        gc.collect()
        self.assertEqual(sum(type(obj) is Browser for obj in gc.get_objects()), before)

    def test_detached_wait_allows_two_native_owners_to_progress(self):
        barrier = threading.Barrier(2)
        with Browser() as a, Browser() as b:
            pages = []

            def entered():
                barrier.wait(timeout=2)

            for browser in (a, b):
                profile = browser.new_profile()
                profile.web_api_overrides.method("Document", "hasFocus", entered)
                pages.append(profile.new_page())
            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                futures = [
                    pool.submit(page.evaluate, "document.hasFocus(); 'overlap'", 3)
                    for page in pages
                ]
                self.assertEqual([f.result(timeout=5) for f in futures], ["overlap", "overlap"])

    def test_profile_stops_all_groups_without_stopping_other_profiles(self):
        with Browser() as browser:
            profile = browser.new_profile()
            profile.web_api_overrides.configure({"Navigator.language": "es"})
            other = browser.new_profile().new_page()
            entered = threading.Event()
            profile.web_api_overrides.method("Document", "hasFocus", entered.set)
            active = []
            for _ in range(2):
                page = profile.new_page()
                self.assertEqual(page.evaluate("navigator.language"), "es")
                entered.clear()
                active.append(
                    page.submit(
                        "try { navigator.productSub } catch {} document.hasFocus(); while(true){}",
                        timeout=8,
                    )
                )
                self.assertTrue(entered.wait(2))
            self.assertEqual(
                profile.web_api_overrides.diagnostics(reset=True),
                {"Navigator.productSub.getter": 2},
            )
            self.assertEqual(profile.web_api_overrides.diagnostics(), {})
            profile.close()
            for op in active:
                with self.assertRaises(NativeError) as stopped:
                    op.result(2)
                self.assertEqual(stopped.exception.status, 4)
            self.assertEqual(other.evaluate("2+2"), "4")
            with self.assertRaises(NativeError):
                profile.new_page()

    def test_async_flood_cancel_and_zero_pending(self):
        async def exercise():
            errors = []
            loop = asyncio.get_running_loop()
            loop.set_exception_handler(lambda loop, context: errors.append(context))
            async with async_api.Browser() as browser:
                entered = threading.Event()
                profile = await browser.new_profile()
                profile.web_api_overrides.method("Document", "hasFocus", entered.set)
                page = await profile.new_page()
                result = await asyncio.gather(*(page.evaluate("42") for _ in range(500)))
                self.assertEqual(result, ["42"] * 500)
                self.assertEqual(pending(), 0)
                # Cancellation before coroutine starts must not submit JavaScript.
                tasks = [
                    asyncio.create_task(page.evaluate("globalThis.unexpected=true"))
                    for _ in range(50)
                ]
                for task in tasks:
                    task.cancel()
                await asyncio.gather(*tasks, return_exceptions=True)
                self.assertEqual(await page.evaluate("typeof unexpected"), "undefined")
                for _ in range(5):
                    entered.clear()
                    task = asyncio.create_task(
                        page.evaluate("document.hasFocus();while(true){}", timeout=3)
                    )
                    self.assertTrue(await asyncio.to_thread(entered.wait, 2))
                    task.cancel()
                    task.cancel()
                    with self.assertRaises(asyncio.CancelledError):
                        await task
                    self.assertEqual(await page.evaluate("7"), "7")
                self.assertEqual(pending(), 0)
            await asyncio.sleep(0)
            gc.collect()
            self.assertEqual(errors, [])

        asyncio.run(exercise())

    def test_owner_busy_does_not_block_async_loop_or_prebind_cancel(self):
        async def exercise():
            async with async_api.Browser() as browser:
                entered = threading.Event()
                profile = await browser.new_profile()
                profile.web_api_overrides.method("Document", "hasFocus", entered.set)
                page = await profile.new_page()
                active = page._native.submit("document.hasFocus();while(true){}", timeout=3)
                self.assertTrue(await asyncio.to_thread(entered.wait, 2))
                queued = asyncio.create_task(page.evaluate("globalThis.shouldNotRun=true"))
                await asyncio.sleep(0)
                queued.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await queued
                active.cancel()
                with self.assertRaises(NativeError):
                    await active.wait()
                self.assertEqual(await page.evaluate("typeof shouldNotRun"), "undefined")
                self.assertEqual(pending(), 0)

        asyncio.run(exercise())

    def test_completed_before_subscribe_and_cached_results(self):
        with Browser() as browser:
            page = browser.new_profile().new_page()
            operation = page.submit("'cached'")
            self.assertEqual(operation.result(), "cached")

            async def finished():
                return await operation.wait()

            self.assertEqual(asyncio.run(finished()), "cached")
            self.assertEqual(operation.result(), "cached")

    def test_shared_operation_independent_waits(self):
        async def exercise(action, pool):
            entered = threading.Event()
            release = threading.Event()

            def load(_):
                entered.set()
                if not release.wait(6):
                    raise AssertionError("request was not released")
                return Response(200, b"shared")

            with Browser() as browser:
                page = browser.new_profile(loader=load).new_page()
                op = page.submit_request("https://fixture.invalid/shared", timeout=5)
                self.assertTrue(entered.wait(2))
                subscribed = op._subscribe()
                gate = threading.Barrier(33, timeout=4)

                def read(short):
                    gate.wait()
                    if short:
                        with self.assertRaises(TimeoutError):
                            op.result(0.06)
                        return
                    try:
                        return op.result(3).body
                    except NativeError as error:
                        return error.status

                try:
                    readers = [pool.submit(read, False) for _ in range(16)]
                    impatient = [pool.submit(read, True) for _ in range(16)]
                    gate.wait()
                    # Long readers must not serialize the short readers' budgets.
                    _, blocked = concurrent.futures.wait(impatient, timeout=0.45)
                    self.assertFalse(blocked)
                    for future in impatient:
                        future.result()
                    self.assertFalse(any(f.done() for f in readers))
                    if action == "cancel":
                        op.cancel()
                    elif action == "close":
                        browser.close()
                    else:
                        release.set()
                    if action == "finish":
                        self.assertEqual((await asyncio.wait_for(subscribed, 2)).body, b"shared")
                        self.assertEqual(op.result().body, b"shared")
                    else:
                        with self.assertRaises(NativeError) as async_error:
                            await asyncio.wait_for(subscribed, 2)
                        with self.assertRaises(NativeError) as cached:
                            op.result()
                        self.assertEqual(async_error.exception.status, 4)
                        self.assertEqual(cached.exception.status, 4)
                    expected = b"shared" if action == "finish" else 4
                    self.assertEqual([f.result(2) for f in readers], [expected] * 16)
                finally:
                    release.set()
                    if not subscribed.done():
                        subscribed.cancel()

        with concurrent.futures.ThreadPoolExecutor(32) as pool:
            for action in ("finish", "cancel", "close"):
                with self.subTest(action=action):
                    asyncio.run(exercise(action, pool))

    def test_loop_closed_before_native_completion(self):
        with Browser() as browser:
            entered = threading.Event()
            profile = browser.new_profile()
            profile.web_api_overrides.method("Document", "hasFocus", entered.set)
            page = profile.new_page()
            operation = page.submit("document.hasFocus();while(true){}", timeout=3)
            self.assertTrue(entered.wait(2))
            loop = asyncio.new_event_loop()

            async def subscribe_only():
                return operation._subscribe()

            future = loop.run_until_complete(subscribe_only())
            loop.close()
            operation.cancel()
            with self.assertRaises(NativeError):
                operation.result(timeout=2)
            deadline = time.monotonic() + 2
            while pending() and time.monotonic() < deadline:
                time.sleep(0.001)
            self.assertEqual(pending(), 0)
            self.assertFalse(future.done())
            self.assertEqual(page.evaluate("11"), "11")

    def test_extension_capacity_and_release_on_close(self):
        browser = Browser()
        profile = browser.new_profile()

        class Callback:
            def __call__(self):
                return "x" * (1024 * 1024 + 1)

        callback = Callback()
        reference = weakref.ref(callback)
        profile.web_api_overrides.method("Document", "hasFocus", callback)
        slot_callable = type(
            "SlotCallable", (), {"__slots__": (), "__call__": lambda self: "slot"}
        )()
        profile.web_api_overrides.getter("Document", "title", slot_callable)
        page = profile.new_page()
        del callback
        gc.collect()
        self.assertIsNotNone(reference())
        with self.assertRaises(NativeError):
            page.evaluate("document.hasFocus()")
        browser.close()
        gc.collect()
        self.assertIsNone(reference())

    def test_subinterpreter_is_rejected(self):
        code = """import _interpreters
interpreter=_interpreters.create()
result=_interpreters.run_string(interpreter,'import pyv8c')
assert result is not None, result
assert 'subinterpreters' in result.msg.lower() or 'subinterpreter' in result.msg.lower(), result
_interpreters.destroy(interpreter)
"""
        result = subprocess.run(
            [sys.executable, "-c", code], capture_output=True, text=True, timeout=10
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_close_with_many_unbound_async_submissions(self):
        async def exercise():
            browser = Browser()
            entered = threading.Event()
            profile = browser.new_profile()
            profile.web_api_overrides.method("Document", "hasFocus", entered.set)
            page = profile.new_page()
            active = page.submit("document.hasFocus();while(true){}", timeout=3)
            self.assertTrue(await asyncio.to_thread(entered.wait, 2))
            tasks = [
                asyncio.create_task(page.submit("'no success'", timeout=None).wait())
                for _ in range(100)
            ]
            await asyncio.sleep(0)
            await asyncio.to_thread(browser.close)
            results = await asyncio.wait_for(asyncio.gather(*tasks, return_exceptions=True), 2)
            self.assertTrue(all(isinstance(r, NativeError) for r in results))
            with self.assertRaises(NativeError):
                active.result(timeout=2)
            self.assertEqual(pending(), 0)

        for _ in range(5):
            asyncio.run(exercise())

    def test_platform_concurrent_start_and_shutdown(self):
        # Call the DLL directly to exercise races outside InterpreterState's lock.
        code = """
import ctypes
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Barrier
from pyv8c import Browser, _pyv8c

root = Path(_pyv8c.__file__).parent
host = ctypes.CDLL(str(root / "pyv8c_runtime.dll"))
start = host.nr_initialize
start.argtypes = [ctypes.c_char_p]
stop = host.nr_shutdown
stop.argtypes = []

def race(fn, expected):
    barrier = Barrier(6)
    def call():
        barrier.wait(timeout=5)
        return fn()
    with ThreadPoolExecutor(6) as pool:
        jobs = [pool.submit(call) for _ in range(6)]
        values = [job.result() for job in jobs]
        assert values == [expected] * 6, values

if sys.argv[1] == "missing":
    race(lambda: start(str(root / "absent").encode()), 7)
    race(stop, 7)
else:
    path = str(root).encode()
    race(lambda: start(path), 0)
    with Browser() as browser:
        race(stop, 12)  # The control endpoint alone holds a platform lease.
        page = browser.new_profile().new_page()
        race(stop, 12)  # Pending, the platform still accepts work.
        assert page.evaluate("6 * 7") == "42"
    race(stop, 0)
    assert stop() == 0 and start(path) == 4
"""
        for mode in ("missing", "live"):
            with self.subTest(mode=mode):
                result = subprocess.run(
                    [sys.executable, "-c", code, mode], capture_output=True, text=True, timeout=20
                )
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_concurrent_interpreter_close_waits_for_terminal_result(self):
        code = r"""
import concurrent.futures, threading
from pyv8c import Browser
from pyv8c import _pyv8c
browser=Browser();page=browser.new_profile().new_page();assert page.evaluate("40+2")=="42"
barrier=threading.Barrier(8)
def close(_):
    barrier.wait(5)
    _pyv8c.close_runtime(_pyv8c._state)
with concurrent.futures.ThreadPoolExecutor(8) as pool:
    assert list(pool.map(close,range(8)))==[None]*8
"""
        result = subprocess.run(
            [sys.executable, "-c", code], capture_output=True, text=True, timeout=30
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_missing_bundle_dependencies_fail_without_fallback(self):
        import pyv8c

        package = Path(pyv8c.__file__).parent
        for missing in ("pyv8c_runtime.dll", "icudtl.dat"):
            with tempfile.TemporaryDirectory(prefix="pyv8c-missing-bundle-") as temporary:
                target = Path(temporary) / "pyv8c"
                shutil.copytree(
                    package, target, ignore=shutil.ignore_patterns(missing, "__pycache__")
                )
                env = os.environ.copy()
                env["PYTHONPATH"] = temporary
                env.pop("PYV8C_RUNTIME_LIBRARY", None)
                code = "from pyv8c import Browser; Browser()"
                result = subprocess.run(
                    [sys.executable, "-c", code],
                    cwd=temporary,
                    env=env,
                    capture_output=True,
                    text=True,
                    timeout=10,
                )
                self.assertNotEqual(result.returncode, 0)
                if missing == "icudtl.dat":
                    self.assertIn("7", result.stderr)
                else:
                    self.assertIn("ImportError", result.stderr)
                self.assertNotIn("thread caused non-unwinding panic", result.stderr)


if __name__ == "__main__":
    unittest.main()
