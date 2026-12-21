"""Run from repo root with build/visit315/Scripts/python.exe tools/bench_navigation.py."""

import asyncio
import hashlib
import json
import statistics
import subprocess
import sys
import time
from collections import Counter
from contextlib import asynccontextmanager
from pathlib import Path

root = Path.cwd()
out = root / "build/runtime-ninja/nav64"
idl = root / "idls/154.0.8030.0.zip"
clock = time.perf_counter


async def worker(port, *, options=None, observe=None):
    from pyv8c import _pyv8c
    from pyv8c.async_api import Browser

    sys.path.append(
        str(
            root
            / "build"
            / ("visit315" if sys._is_gil_enabled() else "visit315t")
            / "Lib/site-packages"
        )
    )
    import psutil

    proc = psutil.Process()

    def mem():
        return proc.memory_info().private / 1048576

    def resources():
        return dict(handles=proc.num_handles(), threads=proc.num_threads(), private_mib=mem())

    data = dict(
        initial=resources(),
        gil=sys._is_gil_enabled(),
        version=sys.version,
        extension=_pyv8c.__file__,
        sha=hashlib.sha256(Path(_pyv8c.__file__).read_bytes()).hexdigest(),
        before=mem(),
    )
    async with Browser(idl_path=str(idl), **(options or {})) as browser:
        profiles = [await browser.new_profile() for _ in range(4)]
        start = clock()
        pages = [await profiles[i % 4].new_page() for i in range(64)]
        data["create"] = (clock() - start) * 1000 / 64

        async def loop(i, p, offset, n):
            times = []
            for j in range(offset, offset + n):
                key = i * 22 + j
                start = clock()
                await p.goto(f"http://127.0.0.1:{port}/{key}/page")
                value = await p.evaluate(
                    "document.readyState+'|'+result+'|'+document.getElementById('check').textContent"
                )
                if value != f"complete|{key + 500500}|{key}":
                    raise ValueError(value)
                times.append((clock() - start) * 1000)
            return times

        async def batch(offset, n):
            return sum(
                await asyncio.gather(*(loop(i, p, offset, n) for i, p in enumerate(pages))), []
            )

        await batch(0, 2)
        data["rounds"] = []
        for r in range(5):
            start = clock()
            cpu = time.process_time()
            lat = await batch(2 + r * 4, 4)
            elapsed = clock() - start
            data["rounds"].append(
                dict(
                    rate=256 / elapsed,
                    cpu=(time.process_time() - cpu) * 1000 / 256,
                    p95=sorted(lat)[243],
                    memory=mem(),
                    lat=lat,
                    resources=resources(),
                )
            )
        if observe is not None:
            data.update(await observe(pages))
    data["closed"] = mem()
    data["on_close"] = resources()
    await asyncio.sleep(0.25)
    data["settled"] = resources()
    rounds = data["rounds"]
    data["rate"] = 1280 / sum(256 / r["rate"] for r in rounds)
    data["cpu"] = statistics.mean(r["cpu"] for r in rounds)
    data["p95"] = sorted(x for r in rounds for x in r["lat"])[1215]
    data["memory"] = statistics.median(r["memory"] for r in rounds)
    print(json.dumps(data))


@asynccontextmanager
async def fixture():
    seen = Counter()

    async def serve(reader, writer):
        try:
            while line := await reader.readline():
                path = line.split()[1].decode()
                await reader.readuntil(b"\r\n\r\n")
                seen[path] += 1
                _, key, file = path.split("/")
                if file == "page":
                    body = f'<!doctype html><body><div id="check">{int(key)}</div><script src="a.js"></script><script defer src="b.js"></script></body>'.encode()
                    mime = b"text/html"
                else:
                    body = (
                        b'globalThis.result=Number(document.getElementById("check").textContent);'
                        if file == "a.js"
                        else b"for(let i=1;i<=1000;i++)result+=i;"
                    )
                    mime = b"text/javascript"
                writer.write(
                    b"HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Type: "
                    + mime
                    + b"\r\nContent-Length: "
                    + str(len(body)).encode()
                    + b"\r\n\r\n"
                    + body
                )
                await writer.drain()
        except ConnectionError:
            pass
        finally:
            writer.close()

    expected = Counter(f"/{i}/{name}" for i in range(1408) for name in ("page", "a.js", "b.js"))
    async with await asyncio.start_server(serve, "127.0.0.1", 0, backlog=256) as server:

        async def run(abi, exe, script, *args):
            seen.clear()
            proc = await asyncio.create_subprocess_exec(
                str(exe),
                "-I",
                script,
                str(server.sockets[0].getsockname()[1]),
                *args,
                stdout=subprocess.PIPE,
            )
            try:
                raw, _ = await asyncio.wait_for(proc.communicate(), 180)
            except TimeoutError:
                subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], check=True)
                raise
            assert proc.returncode == 0 and seen == expected, (
                proc.returncode,
                len(seen),
                seen.total(),
            )
            row = json.loads(raw)
            assert row["gil"] == (abi == "315")
            row.update(requests=seen.total(), abi=abi)
            return row

        yield run


async def main():
    out.mkdir(parents=True, exist_ok=True)
    samples = {}
    async with fixture() as run:
        for abi in ("315", "315t"):
            for idx, kind in enumerate(("old", "new", "new", "old")):
                exe = (
                    root
                    / "build"
                    / (
                        {"old": "verification/verify-visit", "new": "runtime-ninja/verify-"}[kind]
                        + abi
                    )
                    / "Scripts/python.exe"
                )
                row = await run(abi, exe, __file__)
                samples.setdefault(abi + kind, []).append(row)
                row["kind"] = kind
                (out / f"{abi}-{idx}-{kind}.json").write_bytes(json.dumps(row).encode())
                print(
                    abi,
                    kind,
                    [
                        round(row[k], 2)
                        for k in ("create", "rate", "cpu", "p95", "memory", "closed")
                    ],
                    flush=True,
                )

    summary = {
        key: {
            metric: round(statistics.mean(row[metric] for row in rows), 2)
            for metric in ("create", "rate", "cpu", "p95", "memory", "closed")
        }
        for key, rows in samples.items()
    }
    (out / "summary.json").write_text(json.dumps(summary, indent=2))


if __name__ == "__main__":
    asyncio.run(main() if len(sys.argv) == 1 else worker(sys.argv[1]))
