"""Windows P4 probe: isolate page cost from a fixed number of HTTP clients."""

import argparse
import ctypes
import json
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from statistics import median

from pyv8c import Browser

# Independent HTTP/1.1 process. Report actual socket and request counts.
SERVER = """
let requests=0, connections=0;
const server=require('http').createServer((req,res)=>{
  requests++;
  if(process.argv[1]==='1') res.setHeader('Connection','close');
  res.writeHead(200,{'Cache-Control':'no-store','Content-Length':2});
  res.end('ok');
});
server.on('connection',()=>connections++);
server.listen(0,'127.0.0.1',()=>console.log(server.address().port));
process.stdin.on('data',()=>console.log(JSON.stringify({requests,connections})));
process.stdin.on('end',()=>process.exit());
"""


def private_mb():
    # PROCESS_MEMORY_COUNTERS_EX: two DWORDs followed by nine SIZE_Ts.
    fields = (ctypes.c_size_t * 10)()
    size = ctypes.sizeof(fields)
    fields[0] = size
    if not ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(-1), fields, size):
        raise ctypes.WinError()
    return round(fields[-1] / 2**20, 2)


def trial(pool, pages, url, clients, iterations):
    gate = threading.Barrier(clients + 1, timeout=30)

    def run(index):
        gate.wait()
        samples = []
        for j in range(iterations):
            page = pages[(index + j * clients) % len(pages)]
            start = time.perf_counter()
            handle = page.submit_request(url, timeout=15)
            sent = time.perf_counter()
            if handle.result(15).body != b"ok":
                raise ValueError("unexpected response")
            samples.append(((time.perf_counter() - start) * 1000, (sent - start) * 1000))
        return samples

    futures = [pool.submit(run, i) for i in range(clients)]
    start = time.perf_counter()
    cpu = time.process_time()
    gate.wait()
    samples = [s for f in futures for s in f.result()]
    elapsed = time.perf_counter() - start
    cpu = time.process_time() - cpu
    latency, submit = map(sorted, zip(*samples))
    idx = (len(samples) * 95 + 99) // 100 - 1
    return dict(
        rps=len(samples) / elapsed,
        p50=median(latency),
        p95=latency[idx],
        submit95=submit[idx],
        cores=cpu / elapsed,
        cpu_us=cpu * 1e6 / len(samples),
        private_mb=private_mb(),
    )


def measure(args, server):
    url = f"http://127.0.0.1:{int(server.stdout.readline())}/"
    rows = []
    with Browser() as browser:
        profile = browser.new_profile()
        base = private_mb()
        if args.warmup:
            warm = profile.new_page()
            with ThreadPoolExecutor(args.clients) as pool:
                trial(pool, [warm], url, args.clients, args.warmup)
            warm.close()
            del warm
        for n in args.pages:
            before = private_mb()
            start = time.perf_counter()
            pages = [profile.new_page() for _ in range(n)]
            create = (time.perf_counter() - start) * 1000
            ready = private_mb()
            with ThreadPoolExecutor(args.clients) as pool:
                trial(pool, pages, url, args.clients, 2)
                trials = [
                    trial(pool, pages, url, args.clients, args.iterations)
                    for _ in range(args.repeat)
                ]
            start = time.perf_counter()
            for page in pages:
                page.close()
            close = (time.perf_counter() - start) * 1000
            del pages, page
            rows.append(
                dict(
                    n=n,
                    before=before,
                    create_ms=create,
                    ready=ready,
                    close_ms=close,
                    closed=private_mb(),
                    trials=trials,
                )
            )
    server.stdin.write("stats\n")
    server.stdin.flush()
    stats = json.loads(server.stdout.readline())
    if stats["requests"] != args.clients * (
        args.warmup + len(rows) * (2 + args.repeat * args.iterations)
    ):
        raise ValueError(stats)
    print(
        json.dumps(
            dict(
                python=sys.version,
                gil=sys._is_gil_enabled(),
                args=vars(args),
                base=base,
                rows=rows,
                stats=stats,
            ),
            indent=2,
        )
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pages", nargs="+", type=int, default=[1, 4, 8, 16, 32, 64])
    parser.add_argument("--clients", type=int, default=64)
    parser.add_argument("--iterations", type=int, default=16)
    parser.add_argument("--repeat", type=int, default=5)
    parser.add_argument(
        "--warmup",
        type=int,
        default=0,
        help="additional requests per client before measuring any pages",
    )
    parser.add_argument(
        "--close", action="store_true", help="force a fresh TCP connection per request"
    )
    args = parser.parse_args()
    if min(*args.pages, args.clients, args.iterations, args.repeat) < 1 or args.warmup < 0:
        parser.error("counts must be positive")
    with subprocess.Popen(
        ["node", "-e", SERVER, str(int(args.close))],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    ) as server:
        try:
            measure(args, server)
        finally:
            server.terminate()
