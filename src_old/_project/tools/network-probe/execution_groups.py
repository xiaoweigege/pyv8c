"""Single Browser, same Profile: busy JS vs loopback HTTP and CPU scaling."""

import concurrent.futures
import json
import statistics
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from pyv8c import Browser, Interface, Operation, Route, install


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(b"ok")

    def log_message(self, *args):
        pass


def run():
    result = {"gil": sys._is_gil_enabled(), "http_ms": [], "cpu": {}}
    with Browser() as browser, ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            profile = browser.new_profile()
            pages = [profile.new_page() for _ in range(4)]
            url = f"http://127.0.0.1:{server.server_port}/"
            entered = threading.Event()
            install(
                pages[0],
                Interface(
                    "Gate", (Operation("start", Route.PYTHON_EXTENSION, extension=entered.set),)
                ),
            )
            assert pages[1].submit_request(url).result(3).body == b"ok"
            for _ in range(5):
                entered.clear()
                busy = pages[0].submit(
                    "Gate.start(); {const end=Date.now()+300;while(Date.now()<end){}}"
                )
                assert entered.wait(2)
                start = time.perf_counter()
                assert pages[1].submit_request(url).result(3).body == b"ok"
                result["http_ms"].append(round((time.perf_counter() - start) * 1000, 3))
                busy.result(3)
            source = "(()=>{let x=1;for(let i=0;i<15000000;i++)x=Math.imul(x,1664525)+1013904223|0;return x})()"
            expected = pages[0].evaluate(source)
            for p in pages:
                assert p.evaluate(source) == expected
            for n in (1, 2, 4):

                def work(i):
                    return pages[i % n].evaluate(source)

                samples = []
                with concurrent.futures.ThreadPoolExecutor(n) as pool:
                    for _ in range(5):
                        t = time.perf_counter()
                        cpu = time.process_time()
                        assert list(pool.map(work, range(16))) == [expected] * 16
                        elapsed = time.perf_counter() - t
                        samples.append([16 / elapsed, (time.process_time() - cpu) / elapsed])
                result["cpu"][n] = {
                    "eval_s": statistics.median(x for x, y in samples),
                    "cores": statistics.median(y for x, y in samples),
                    "samples": samples,
                }
        finally:
            server.shutdown()
            worker.join()
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    run()
