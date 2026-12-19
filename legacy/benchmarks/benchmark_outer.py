"""外层固定负载；通过不同安装目录对比，原始样本不重录为收益。"""

import argparse
import asyncio
import json
import statistics
import time
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--label", required=True)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--resource-handshake", action="store_true")
    args = parser.parse_args()
    started = time.perf_counter()
    # Only the archived, isolated ctypes measurement uses its original package name.
    if args.label == "ctypes":
        from pyv8c_runtime import Browser
    else:
        from pyv8c import Browser
    imported = time.perf_counter() - started

    def mark(stage):
        if args.resource_handshake:
            print(stage, flush=True)
            input()

    mark("imported")
    samples = []
    for _ in range(args.rounds):
        cpu = time.process_time()
        begin = time.perf_counter()
        browser = Browser()
        page = browser.new_profile().new_page()
        created = time.perf_counter() - begin
        durations = []
        for _ in range(100):
            begin = time.perf_counter()
            assert page.evaluate("1+2") == "3"
            durations.append(time.perf_counter() - begin)
        begin = time.perf_counter()
        assert (
            page.evaluate("(()=>{let x=0;for(let i=0;i<1000000;i++)x+=i;return x})()")
            == "499999500000"
        )
        long_call = time.perf_counter() - begin

        async def batch():
            return await asyncio.gather(*(page.evaluate_async("42") for _ in range(100)))

        begin = time.perf_counter()
        assert asyncio.run(batch()) == ["42"] * 100
        asynchronous = time.perf_counter() - begin
        mark("active")
        begin = time.perf_counter()
        browser.close()
        samples.append(
            dict(
                create=created,
                small_median=statistics.median(durations),
                small_min=min(durations),
                small_p95=sorted(durations)[94],
                long_call=long_call,
                async_100=asynchronous,
                close=time.perf_counter() - begin,
                cpu=time.process_time() - cpu,
            )
        )
        mark("closed")
    if args.resource_handshake:
        if args.label == "ctypes":
            from pyv8c_runtime import _ffi

            _ffi.shutdown()
        else:
            from pyv8c import _runtime

            _runtime.close_runtime(_runtime._state)
        mark("runtime_closed")
    args.output.write_text(
        json.dumps(dict(label=args.label, import_seconds=imported, samples=samples), indent=2),
        encoding="utf-8",
    )


if __name__ == "__main__":
    main()
