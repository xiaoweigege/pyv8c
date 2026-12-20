"""Run consecutive Browser lifetimes and fresh-process navigation benchmarks on Windows."""

import argparse
import asyncio
import ctypes
import gc
import json
import subprocess


def memory():
    from full_navigation import snapshot

    counters = (ctypes.c_size_t * 10)()
    counters[0] = ctypes.sizeof(counters)
    if not ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(-1), counters, counters[0]):
        raise ctypes.WinError()
    physical = (ctypes.c_ulonglong * 8)()
    physical[0] = ctypes.sizeof(physical)
    if not ctypes.windll.kernel32.GlobalMemoryStatusEx(physical):
        raise ctypes.WinError()
    return dict(
        **snapshot(),
        rss=round(counters[2] / 2**20),
        faults=counters[0] >> 32,
        free=round(physical[2] / 2**20),
    )


def cycles(args):
    from full_navigation import SERVER, Browser, run

    with subprocess.Popen(
        ["node", "-e", SERVER, "0"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
    ) as server:
        try:
            url = f"http://127.0.0.1:{int(server.stdout.readline())}/"
            for i in range(args.cycles):
                initial = memory()
                with Browser() as browser:
                    rows = asyncio.run(run(args, url, browser))
                    live = memory()
                closed = memory()
                del browser
                gc.collect()
                print(
                    json.dumps(
                        dict(
                            cycle=i,
                            initial=initial,
                            live=live,
                            closed=closed,
                            gc=memory(),
                            rows=rows,
                        )
                    ),
                    flush=True,
                )
            server.stdin.write("stats\n")
            server.stdin.flush()
            stats = json.loads(server.stdout.readline())
            if stats["requests"] != args.cycles * args.pages * (2 + args.repeat * args.visits) * 3:
                raise ValueError(stats)
        finally:
            server.terminate()


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--cycles", type=int, default=5)
    ap.add_argument("--pages", type=int, default=16)
    ap.add_argument("--profiles", type=int, default=4)
    ap.add_argument("--repeat", type=int, default=1)
    ap.add_argument("--visits", type=int, default=2)
    ap.set_defaults(progress=False)
    cycles(ap.parse_args())


if __name__ == "__main__":
    main()
