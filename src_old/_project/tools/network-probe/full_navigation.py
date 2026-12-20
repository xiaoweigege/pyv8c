"""Windows loopback full navigation benchmark. Run each configuration in a fresh process."""

import argparse
import asyncio
import ctypes
import gc
import json
import statistics
import subprocess
import sys
import time

from page_scaling import private_mb
from pyv8c import Browser

SERVER = r"""
const http=require('http'); let connections=0,requests=0;
const html=`<!doctype html><body><div id="target"></div><script src="/work.js"></script><script src="/ready.js"></script></body>`;
const files={'/':html,'/work.js':`let total=0;for(let i=0;i<10000;i++) total+=i;document.getElementById('target').setAttribute('data-total', String(total));`, '/ready.js':`window.result=document.getElementById('target').getAttribute('data-total');`};
const server=http.createServer((req,res)=>{
 requests++;if(process.argv[1]==='1')res.setHeader('Connection','close');
 res.writeHead(files[req.url]?200:404,{'Content-Type':req.url==='/'?'text/html':'application/javascript','Cache-Control':'no-store'});
 res.end(files[req.url]);
});
server.on('connection',()=>connections++);
server.listen(0,'127.0.0.1',()=>console.log(server.address().port));
process.stdin.on('end',()=>process.exit());
process.stdin.on('data',()=>console.log(JSON.stringify({connections,requests})));
"""


def snapshot():
    handles = ctypes.c_ulong()
    if not ctypes.windll.kernel32.GetProcessHandleCount(ctypes.c_void_p(-1), ctypes.byref(handles)):
        raise ctypes.WinError()
    return dict(private_mb=private_mb(), handles=handles.value)


async def run(args, url, browser):
    profiles = [browser.new_profile() for _ in range(args.profiles)]
    creation_start = time.perf_counter()
    pages = [profiles[i % len(profiles)].new_page() for i in range(args.pages)]

    create_ms = (time.perf_counter() - creation_start) * 1000 / len(pages)

    async def visit(page):
        start = time.perf_counter()
        if await page.goto_async(url) != url:
            raise ValueError("navigation URL mismatch")
        loaded = time.perf_counter()
        value = await page.evaluate_async("document.readyState + ':' + window.result")
        if value != "complete:49995000":
            raise ValueError(value)
        end = time.perf_counter()
        return [(end - start) * 1000, (loaded - start) * 1000, (end - loaded) * 1000]

    async def worker(page, count):
        return [await visit(page) for _ in range(count)]

    async def batch(count):
        t = time.perf_counter()
        cpu = time.process_time()
        groups = await asyncio.gather(*(worker(p, count) for p in pages))
        elapsed = time.perf_counter() - t
        cpu = time.process_time() - cpu
        latency, load, evaluate = map(sorted, zip(*(x for group in groups for x in group)))
        n = len(latency)
        return dict(
            create_ms=create_ms,
            pps=n / elapsed,
            p50=statistics.median(latency),
            p95=latency[(95 * n + 99) // 100 - 1],
            goto50=statistics.median(load),
            cores=cpu / elapsed,
            cpu_ms=1000 * cpu / n,
            eval50=statistics.median(evaluate),
            **snapshot(),
        )

    await batch(2)
    rows = []
    for _ in range(args.repeat):
        rows.append(await batch(args.visits))
        if args.progress:
            print(json.dumps(rows[-1]), file=sys.stderr, flush=True)
    return rows


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--pages", type=int, default=8)
    ap.add_argument("--profiles", type=int, default=4)
    ap.add_argument("--visits", type=int, default=8)
    ap.add_argument("--repeat", type=int, default=5)
    ap.add_argument("--close", action="store_true")
    ap.add_argument("--progress", action="store_true", help="emit each completed batch on stderr")
    args = ap.parse_args()
    if min(args.pages, args.profiles, args.visits, args.repeat) < 1 or args.pages < args.profiles:
        ap.error("invalid counts")
    with subprocess.Popen(
        ["node", "-e", SERVER, str(int(args.close))],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    ) as server:
        try:
            url = f"http://127.0.0.1:{int(server.stdout.readline())}/"
            before = snapshot()
            with Browser() as browser:
                rows = asyncio.run(run(args, url, browser))
            after = snapshot()
            del browser
            gc.collect()
            collected = snapshot()
            server.stdin.write("stats\n")
            server.stdin.flush()
            stats = json.loads(server.stdout.readline())
            if stats["requests"] != 3 * args.pages * (2 + args.visits * args.repeat):
                raise ValueError(stats)
            print(
                json.dumps(
                    dict(
                        gil=sys._is_gil_enabled(),
                        config=vars(args),
                        stats=stats,
                        before=before,
                        after=after,
                        collected=collected,
                        rows=rows,
                        median={k: statistics.median(r[k] for r in rows) for k in rows[0]},
                    )
                )
            )
        finally:
            server.terminate()
