import asyncio
import json

import pytest

from pyv8c import Browser, LogConfig
from pyv8c.async_api import Browser as AsyncBrowser
from pyv8c.logging import _record


def test_log_record_validation_is_bounded():
    with pytest.raises(ValueError, match="non-finite"):
        _record("event", "", "INFO", {"value": float("nan")})
    fields = []
    fields.append(fields)
    with pytest.raises(ValueError, match="cycles"):
        _record("event", "", "INFO", {"value": fields})
    with pytest.raises(ValueError, match="64 KiB"):
        _record("event", "", "INFO", {"value": "x" * (64 * 1024)})


def test_logging_publish_flush_and_error_fields(tmp_path):
    path = tmp_path / "runtime.log"
    with Browser(log=LogConfig(output=path)) as browser:
        assert browser.logs is not None
        receipt = browser.logs.write("test.published", fields={"ok": True})
        assert receipt.event_id and receipt.publish_sequence == 1
        assert browser.logs.flush() == 1
        stats = browser.logs.stats()
        assert stats.state == "open"
        assert stats.published == stats.written == stats.durable == 1
    assert "test.published" in path.read_text(encoding="utf-8")


def test_logging_jsonl_and_async_cancellation(tmp_path):
    path = tmp_path / "runtime.jsonl"

    async def run():
        async with AsyncBrowser(log=LogConfig(output=path, format="jsonl")) as browser:
            assert browser.logs is not None
            task = asyncio.create_task(browser.logs.write("test.async", fields={"ok": 1}))
            receipt = await asyncio.wait_for(task, timeout=5)
            assert receipt.publish_sequence == 1
            assert await browser.logs.flush(timeout=5) == 1

    asyncio.run(run())
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
    assert len(rows) == 1 and rows[0]["event"]["name"] == "test.async"
