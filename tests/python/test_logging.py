import asyncio
import json
import subprocess
import sys
import time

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
        receipt = browser.logs.bind(ok=True).info("test.{}", "published")
        assert receipt.event_id and receipt.publish_sequence == 1
        assert browser.logs.flush() == 1
        stats = browser.logs.stats()
        assert stats.state == "open"
        assert stats.published == stats.written == stats.durable == 1
    text = path.read_text(encoding="utf-8")
    assert "test.published ok=true" in text
    assert ":test_logging_publish_flush_and_error_fields:" in text


def test_relative_log_output_is_resolved_at_configuration_time(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    config = LogConfig(output="session.txt")
    elsewhere = tmp_path / "other"
    elsewhere.mkdir()
    monkeypatch.chdir(elsewhere)
    with Browser(log=config) as browser:
        browser.logs.info("session started")
    assert "session started" in (tmp_path / "session.txt").read_text(encoding="utf-8")
    assert not (tmp_path / "session.txt.idx").exists()
    assert not list(elsewhere.iterdir())


@pytest.mark.parametrize("format", ["loguru", "jsonl"])
def test_writer_drains_published_batch_after_host_termination(tmp_path, format):
    path = tmp_path / "terminated.log"
    script = """
import ctypes, sys
from pyv8c import Browser, LogConfig
browser = Browser(log=LogConfig(output=sys.argv[1], format=sys.argv[2]))
for i in range(512):
    receipt = browser.logs.write("before-exit", message=f"record-{i:04}", fields={"i": i})
assert receipt.publish_sequence == 512
ctypes.windll.kernel32.TerminateProcess(ctypes.windll.kernel32.GetCurrentProcess(), 0)
"""
    subprocess.run([sys.executable, "-I", "-c", script, str(path), format], check=True, timeout=20)
    deadline = time.monotonic() + 10
    while True:
        text = path.read_text(encoding="utf-8")
        lines = text.splitlines()
        if len(lines) == 512 and text.endswith("\n"):
            break
        assert time.monotonic() < deadline, f"writer only wrote {len(lines)} records"
        time.sleep(0.01)
    if format == "jsonl":
        assert [json.loads(line)["fields"]["i"] for line in lines] == list(range(512))
    else:
        assert all(f"record-{i:04} i={i}" in line for i, line in enumerate(lines))
    assert not path.with_name(path.name + ".idx").exists()


def test_logging_jsonl_and_async_publication(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    path = tmp_path / "nested" / "runtime.jsonl"

    async def run():
        async with AsyncBrowser(
            log=LogConfig(output="nested/runtime.jsonl", format="jsonl")
        ) as browser:
            assert browser.logs is not None
            task = asyncio.create_task(browser.logs.write("test.async", fields={"ok": 1}))
            receipt = await asyncio.wait_for(task, timeout=5)
            assert receipt.publish_sequence == 1
            assert await browser.logs.flush(timeout=5) == 1
            logs = browser.logs
            assert logs.info("app.started", message="开始加载").publish_sequence == 2
            page = logs.bind(page=2)
            page.success("加载 {} 完成，用时 {ms:.1f} ms", "首页", ms=1.25)
            try:
                raise ValueError("失败")
            except ValueError:
                page.exception("加载失败")
            logs.log("CRITICAL", "结束 {message}", message="测试")

    asyncio.run(run())
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
    first, started, success, error, critical = rows
    assert first["name"] == "test.async" and first["fields"] == {"ok": 1}
    assert started["name"] == "app.started" and started["message"] == "开始加载"
    assert started["level"] == "INFO" and started["function"] == "run"
    assert success["level"] == "SUCCESS" and success["fields"] == {"page": 2}
    assert success["message"] == "加载 首页 完成，用时 1.2 ms"
    assert error["level"] == "ERROR" and error["function"] == "run"
    assert "Traceback" in error["message"] and "ValueError: 失败" in error["message"]
    assert critical["level"] == "CRITICAL" and critical["fields"] == {}
    assert critical["message"] == "结束 测试"


def test_console_logging_and_jsonl_mirror(tmp_path, monkeypatch):
    with pytest.raises(ValueError, match="output"):
        LogConfig()
    with pytest.raises(ValueError, match="output"):
        LogConfig(output="")
    monkeypatch.delenv("NO_COLOR", raising=False)
    monkeypatch.setenv("FORCE_COLOR", "1")
    path = tmp_path / "mirror.jsonl"
    script = """
import sys
from pyv8c import Browser, LogConfig

with Browser(log=LogConfig(console=True)) as browser:
    logs = browser.logs
    logs.warning("控制台")
    assert logs.flush() == 1
    assert logs.stats().written == 1 and logs.stats().durable == 0

with Browser(log=LogConfig(console=True, output=sys.argv[1], format="jsonl")) as browser:
    logs = browser.logs
    logs.error("双输出")
    assert logs.flush() == 1
    assert logs.stats().durable == 1
assert logs.stats().console_dropped == 0
"""
    result = subprocess.run(
        [sys.executable, "-I", "-c", script, str(path)],
        cwd=tmp_path,
        check=True,
        capture_output=True,
        timeout=30,
    )
    text = result.stderr.decode("utf-8")
    assert not result.stdout and "\x1b[33;1mWARNING " in text and "\x1b[31;1mERROR   " in text
    assert text.count("控制台") == text.count("双输出") == 1
    assert json.loads(path.read_bytes())["message"] == "双输出"
    assert list(tmp_path.iterdir()) == [path]


def test_stalled_console_does_not_block_file(tmp_path):
    path = tmp_path / "blocked.jsonl"
    script = """
import sys
from pyv8c import Browser, LogConfig

with Browser(log=LogConfig(console=True, output=sys.argv[1], format="jsonl")) as browser:
    logs = browser.logs
    for i in range(1024):
        logs.write("blocked", message="x"*1024, fields={"i": i})
    assert logs.flush(timeout=5) == 1024
    assert logs.stats().durable == 1024
assert logs.stats().console_dropped > 0
"""
    # Keep the pipe open without reading until the Browser and sidecar exit.
    with subprocess.Popen(
        [sys.executable, "-I", "-c", script, str(path)], stderr=subprocess.PIPE
    ) as child:
        try:
            assert child.wait(timeout=15) == 0
        finally:
            if child.poll() is None:
                child.kill()
    rows = [json.loads(line) for line in path.read_bytes().splitlines()]
    assert [row["fields"]["i"] for row in rows] == list(range(1024))
    assert all(row["message"] == "x" * 1024 for row in rows)
