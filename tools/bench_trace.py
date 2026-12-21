"""Run from repo root. Save verify-315[t] in trace-bench/base (P5), t5 (--deep)
or t6 (--acceptance). Each pair runs all modes serially, forwards and backwards.
"""

import argparse
import asyncio
import json
import statistics
import sys
import time
from collections import Counter
from pathlib import Path

# Workers use -I so they load only the wheel under test and these benchmark helpers.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench_navigation as nav  # noqa: E402

build = Path("build/runtime-ninja")
out = build / "trace-bench"
iterations = 16
query_kinds = ("has", "descriptor")


async def worker(port, mode, deep, *, report=False):
    options = {}
    if mode == "on":
        options["trace"] = True
    elif mode in ("deep", "deep-query"):
        from pyv8c import TraceConfig

        # Each page does 22 x 1000 global read/modify/write operations.
        # Only unfiltered deep needs a larger buffer for the post-navigation drain.
        options["trace"] = (
            TraceConfig(mode="deep", buffer_size=65536)
            if mode == "deep"
            else TraceConfig(mode="deep", events=query_kinds)
        )
    elif mode == "filtered":
        from pyv8c import TraceConfig

        # A real IDL interface not touched by the test page or getter.
        options["trace"] = TraceConfig(interfaces=["DOMRect"])

    async def drain(page):
        if not options:
            return ()
        batch = await page.read_trace()
        assert batch.dropped == 0
        return batch.events

    async def series(page, metrics, name, n, body, expected, kinds):
        js = f"""(() => {{
            let total = 0;
            for (let i = 0; i < {n}; i++) {{ {body} }}
            return total;
        }})()"""
        elapsed, export = [], []
        for i in range(iterations + 3):
            start = time.perf_counter_ns()
            result = await page.evaluate(js)
            stop = time.perf_counter_ns()
            events = await drain(page)
            end = time.perf_counter_ns()
            assert result == str(n * expected), (name, result)
            probes = Counter(e.kind for e in events if e.route == "property")
            bindings = len(events) - probes.total()
            assert bindings == (n if name == "getter" and mode in ("on", "deep") else 0)
            if mode in ("deep", "deep-query"):
                if mode == "deep-query":
                    assert all(k in query_kinds for k in probes), (name, probes)
                member = "benchTemp" if name.endswith("_expando") else "benchValue"
                target = Counter(
                    e.kind for e in events if e.member == member and e.route == "property"
                )
                for kind in kinds:
                    if mode == "deep" or kind in query_kinds:
                        assert target[kind] >= n, (name, target, probes)
                assert all(e.outcome == "probe" for e in events if e.route == "property")
            else:
                assert not probes
            if i >= 3:
                elapsed.append((stop - start) / n)
                export.append((end - stop) / n)
        metrics[name + "_ns"] = statistics.median(elapsed)
        metrics[name + "_samples_ns"] = elapsed
        metrics[name + "_drain_ns"] = statistics.median(export)
        metrics[name + "_probes"] = probes
        metrics[name + "_iterations"] = n

    async def measure_pages(pages):
        # Navigation has finished. Time both passes separately on the same buffers.
        metrics = {}
        if report:
            start = time.perf_counter()
            snapshots = [await p.trace_report(limit=None) for p in pages]
            metrics["page_report_ms"] = (time.perf_counter() - start) * 1000

        start = time.perf_counter()
        counts = [len(await drain(p)) for p in pages]
        metrics["page_drain_ms"] = (time.perf_counter() - start) * 1000
        metrics["page_events"] = sum(counts)
        assert (metrics["page_events"] > 0) == (mode in ("on", "deep", "deep-query"))
        if report:
            for snapshot, count in zip(snapshots, counts, strict=True):
                assert snapshot.dropped == 0 and snapshot.total == count
                assert sum(g.count for g in snapshot.groups) == count
                if mode == "deep-query":
                    assert snapshot.probes == count
                    assert all(
                        g.sample.kind in query_kinds and g.sample.route == "property"
                        for g in snapshot.groups
                    )
            metrics["page_report_groups"] = sum(len(s.groups) for s in snapshots)
            metrics["page_report_probes"] = sum(s.probes for s in snapshots)
        return metrics

    async def measure(pages):
        metrics = await measure_pages(pages)
        page = pages[0]
        value = await page.evaluate("const benchNav = navigator; benchNav.hardwareConcurrency")
        await drain(page)
        await series(
            page,
            metrics,
            "getter",
            2048 if deep else 4096,
            "total += benchNav.hardwareConcurrency;",
            int(value),
            (),
        )
        if deep:
            # Avoid extra Window.Object lookups while timing the target operation.
            await page.evaluate(
                "const benchDescriptor = Object.getOwnPropertyDescriptor, "
                "benchDefine = Object.defineProperty;"
            )
            for name, target in (("rect", "new DOMRect()"), ("window", "window")):
                obj = "bench" + name
                await page.evaluate(f"const {obj} = {target}; {obj}.benchValue = 7")
                await drain(page)
                await series(
                    page,
                    metrics,
                    name + "_has",
                    2048,
                    f"total += 'benchValue' in {obj};",
                    1,
                    ("has",),
                )
                await series(
                    page,
                    metrics,
                    name + "_descriptor",
                    2048,
                    f"total += benchDescriptor({obj}, 'benchValue').value;",
                    7,
                    ("descriptor",),
                )
                # Time a complete expando lifecycle, not a single read or write.
                await series(
                    page,
                    metrics,
                    name + "_expando",
                    512,
                    f"""benchDefine({obj}, 'benchTemp',
                        {{value: 1, writable: true, configurable: true}});
                        {obj}.benchTemp = 2;
                        total += {obj}.benchTemp;
                        total += delete {obj}.benchTemp;""",
                    3,
                    ("define", "set", "get", "delete"),
                )
        return metrics

    await nav.worker(port, options=options, observe=measure)


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline-only", action="store_true")
    suite = parser.add_mutually_exclusive_group()
    suite.add_argument("--deep", action="store_true", help="compare T5 with property probes")
    suite.add_argument(
        "--acceptance",
        action="store_true",
        help="compare T6 and current wheels, including deep, has/descriptor and report timing",
    )
    parser.add_argument("--pairs", type=int, default=1, help="forward + reverse measurement pairs")
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("--pairs must be positive")
    deep = args.deep or args.acceptance
    if args.acceptance:
        baseline = ("t6-off", "t6-on")
        modes = ("t6-off", "off", "t6-on", "on", "deep", "deep-query")
        output = out / "acceptance"
    elif args.deep:
        baseline = ("t5-off", "t5-on")
        modes = ("t5-off", "off", "t5-on", "on", "deep")
        output = out / "deep"
    else:
        baseline = ("base",)
        modes = (*baseline, "off", "on", "filtered")
        output = out
    output.mkdir(parents=True, exist_ok=True)
    samples = {}
    order = baseline if args.baseline_only else (modes + modes[::-1]) * args.pairs
    metrics = (
        "create",
        "rate",
        "p95",
        "cpu",
        "memory",
        "closed",
        "page_events",
        "page_drain_ms",
        "getter_ns",
        "getter_drain_ns",
    )
    if deep:
        metrics += tuple(
            f"{obj}_{op}_ns"
            for obj in ("rect", "window")
            for op in ("has", "descriptor", "expando")
        )
    report_modes = ("on", "deep", "deep-query") if args.acceptance else ()

    def fields(mode):
        if mode in report_modes:
            return metrics + ("page_report_ms", "page_report_groups", "page_report_probes")
        return metrics

    async with nav.fixture() as run:
        for abi in ("315", "315t"):
            for i, mode in enumerate(order):
                sdk = build
                worker_mode = mode
                if mode in baseline:
                    version, _, suffix = mode.partition("-")
                    sdk = out / version
                    worker_mode = suffix or mode
                exe = sdk / f"verify-{abi}/Scripts/python.exe"
                flags = ("--report",) if mode in report_modes else ()
                data = await run(abi, exe, __file__, worker_mode, str(int(deep)), *flags)
                data["mode"] = mode
                samples.setdefault(f"{abi}-{mode}", []).append(data)
                (output / f"{abi}-{i}-{mode}.json").write_text(json.dumps(data))
                print(abi, mode, {k: round(data[k], 2) for k in fields(mode)}, flush=True)
    summary = {
        key: {k: round(statistics.mean(row[k] for row in rows), 2) for k in fields(rows[0]["mode"])}
        for key, rows in samples.items()
    }
    filename = "baseline.json" if args.baseline_only else "summary.json"
    (output / filename).write_text(json.dumps(summary, indent=2))


if __name__ == "__main__":
    if len(sys.argv) in (4, 5) and sys.argv[1].isdigit():
        asyncio.run(
            worker(sys.argv[1], sys.argv[2], sys.argv[3] == "1", report="--report" in sys.argv)
        )
    else:
        asyncio.run(main())
