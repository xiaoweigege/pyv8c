"""Measure loopback request latency and owner throughput at fixed concurrency."""

import argparse
import concurrent.futures
import json
import statistics
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from pyv8c import Browser


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        with self.server.lock:
            self.server.requests += 1
        body = b"ok"
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_args):
        pass


def percentile(values, percentile):
    return sorted(values)[max(0, (len(values) * percentile + 99) // 100 - 1)]


def run_level(pages, origin, concurrency, count):
    def request(index):
        started = time.perf_counter()
        result = (
            pages[index % len(pages)]
            .submit_request(f"{origin}/request-{concurrency}-{index}", timeout=15)
            .result(15)
        )
        if result.body != b"ok":
            raise AssertionError(f"Unexpected response body: {result.body!r}")
        return time.perf_counter() - started

    started = time.perf_counter()
    with concurrent.futures.ThreadPoolExecutor(max_workers=concurrency) as pool:
        latencies = list(pool.map(request, range(count)))
    elapsed = time.perf_counter() - started
    return {
        "concurrency": concurrency,
        "requests": count,
        "seconds": elapsed,
        "throughput_per_second": count / elapsed,
        "latency_ms_p50": statistics.median(latencies) * 1000,
        "latency_ms_p95": percentile(latencies, 95) * 1000,
        "latency_ms_p99": percentile(latencies, 99) * 1000,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--repeat", type=int, default=3)
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("--repeat must be positive")
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.lock = threading.Lock()
    server.requests = 0
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        with Browser() as browser:
            profile = browser.new_profile()
            pages = [profile.new_page() for _ in range(4)]
            origin = f"http://127.0.0.1:{server.server_port}"
            levels = (1, 4, 16, 64)
            for concurrency in levels:
                run_level(pages, origin, concurrency, 8)
            trials = [
                run_level(pages, origin, concurrency, 256)
                for _ in range(args.repeat)
                for concurrency in levels
            ]
            if server.requests != len(levels) * (8 + 256 * args.repeat):
                raise AssertionError(f"Unexpected request count: {server.requests}")
            results = []
            for concurrency in levels:
                group = [trial for trial in trials if trial["concurrency"] == concurrency]
                results.append(
                    {
                        "concurrency": concurrency,
                        "repeats": len(group),
                        "throughput_per_second_median": statistics.median(
                            trial["throughput_per_second"] for trial in group
                        ),
                        "latency_ms_p50_median": statistics.median(
                            trial["latency_ms_p50"] for trial in group
                        ),
                        "latency_ms_p95_median": statistics.median(
                            trial["latency_ms_p95"] for trial in group
                        ),
                        "latency_ms_p99_median": statistics.median(
                            trial["latency_ms_p99"] for trial in group
                        ),
                    }
                )
            print(
                json.dumps(
                    {
                        "python": sys.version,
                        "gil_enabled": sys._is_gil_enabled(),
                        "requests_received": server.requests,
                        "trials": trials,
                        "results": results,
                    },
                    indent=2,
                )
            )
    finally:
        server.shutdown()
        server.server_close()
        thread.join()


if __name__ == "__main__":
    main()
