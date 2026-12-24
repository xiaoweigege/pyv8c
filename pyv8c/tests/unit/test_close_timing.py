"""Close phase diagnostics treat the WebSocket close grace as normal."""
import pytest
from loguru import logger

from pyv8c.foundation import close_timing


def capture(monkeypatch, elapsed, *, fail=False):
    times = iter((0.0, elapsed))
    monkeypatch.setattr(close_timing, "perf_counter", lambda: next(times))
    records = []
    sink = logger.add(
        lambda message: records.append((message.record["level"].name, message.record["message"])),
        level="DEBUG", filter=lambda record: record["extra"].get("close_timing", False))
    try:
        class Owner:
            pass
        owner = Owner()
        if fail:
            with pytest.raises(RuntimeError, match="boom"):
                with close_timing.close_phase(owner, "phase"):
                    raise RuntimeError("boom")
        else:
            with close_timing.close_phase(owner, "phase"):
                pass
    finally:
        logger.remove(sink)
    return records


def test_expected_websocket_grace_does_not_warn(monkeypatch):
    records = capture(monkeypatch, 0.503)
    assert len(records) == 1
    level, message = records[0]
    assert level == "DEBUG"
    assert " phase finished in 0.503s" in message


def test_slow_close_warns_at_one_second(monkeypatch):
    level, _ = capture(monkeypatch, 1.0)[0]
    assert level == "WARNING"


def test_failed_close_records_failure_and_reraises(monkeypatch):
    level, message = capture(monkeypatch, 0.1, fail=True)[0]
    assert level == "DEBUG"
    assert " phase failed in 0.100s" in message
