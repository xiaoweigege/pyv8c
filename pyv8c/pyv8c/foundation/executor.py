"""Dedicated-thread driver for Worker runtimes and for threaded pages."""

from __future__ import annotations

import threading
import time

from . import execution_state as state
from . import timer_resolution
from .logging import logger


class RealmExecutor(state.ExecutionState):
    """Advance shared execution state on one dedicated owner thread."""

    def __init__(self, name="pyv8c-realm", *, auto_pump=True, default_timeout=state._UNSET,
                 on_closed=None, on_failed=None):
        super().__init__(auto_pump=auto_pump, default_timeout=default_timeout)
        # Set when the pump itself raised. Callers then fail fast.
        self.failed = False
        self._on_closed = on_closed
        self._on_failed = on_failed
        self._thread = threading.Thread(target=self._run, name=name, daemon=True)
        self._thread.start()

    def wakeup(self):
        """Publish a wake after publishing work; the sequence survives early signals."""
        with self._wake_condition:
            self._wake_sequence += 1
            self._wake_condition.notify()

    def _sleep(self, observed):
        """Park only if no wake has arrived since the pump began its work scan.

        No queue lock is acquired while holding the wake condition. Publication
        racing any scan is retained in the sequence, and Condition.wait releases
        the lock atomically with entering the wait. No signal is ever cleared.
        """
        # The pump already tried every work source. Any later publication
        # changes the sequence; elapsed timers are covered by the deadline.
        # Do not repeat the entire readiness scan before parking.
        seconds = self._next_deadline()
        deadline = None if seconds is None else time.monotonic() + max(0.0, seconds)
        with self._wake_condition:
            if self.closed or self._wake_sequence != observed:
                return
            with timer_resolution.hold(enabled=deadline is not None):
                while not self.closed and self._wake_sequence == observed:
                    remaining = None if deadline is None else deadline - time.monotonic()
                    if remaining is not None and remaining <= 0:
                        break
                    self._wake_condition.wait(remaining)

    def _run(self):
        self._owner_ident = threading.get_ident()
        try:
            self._drive()
        finally:
            # A thread that went away for any reason must take its callers with it:
            # a closed executor fails fast instead of blocking them until timeout.
            self._closed.set()
            self._fail_pending()

    def _drive(self):
        while not self._closed.is_set():
            try:
                self._pump()
            except BaseException:
                with self._submit_lock:
                    self.failed = True
                failed, self._on_failed = self._on_failed, None
                if failed is not None:
                    failed(self)
                raise

    def _check_admission(self):
        if self.failed:
            raise RuntimeError("realm executor failed")
        super()._check_admission()

    def close(self, timeout=5):
        self._close_commands()
        if not self.is_owner_thread():
            self._thread.join(timeout)
            if self._thread.is_alive():
                # A leaked owner thread keeps the isolate alive; say so.
                logger.warning(f"{self._thread.name} did not exit within {timeout}s")
        callback, self._on_closed = self._on_closed, None
        self._on_failed = None
        if callback is not None:
            callback(self)


__all__ = ["RealmExecutor"]
