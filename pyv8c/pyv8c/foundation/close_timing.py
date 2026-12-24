"""Close phase diagnostics shared by the runtime and its transports."""

from contextlib import contextmanager
from time import perf_counter

from .logging import logger

# WebSocket teardown allows a 0.5s graceful-close grace, so expected page and
# browser close chains can take just over 0.5s; warn only beyond that.
_WARN_AFTER = 1.0


@contextmanager
def close_phase(owner, phase):
    started = perf_counter()
    status = "finished"
    try:
        yield
    except BaseException:
        status = "failed"
        raise
    finally:
        elapsed = perf_counter() - started
        logger.bind(close_timing=True).log(
            "WARNING" if elapsed >= _WARN_AFTER else "DEBUG",
            "close {}#{:x} {} {} in {:.3f}s", type(owner).__name__, id(owner), phase, status, elapsed,
        )
