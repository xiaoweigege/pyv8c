"""Local, offline N4 comparison. Capture with Chrome, compare installed wheels separately."""

import argparse
import json
import subprocess
import sys
import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from time import monotonic, sleep
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]

HTML = b"""<!doctype html><html><head><title> N4 &amp; test </title></head>
<body><div id="fixture" data-count="2">one<span>two</span></div>
<script>
  globalThis.sequence = ['inline:' + document.readyState];
  document.addEventListener('DOMContentLoaded', () => sequence.push('dom:' + document.readyState));
  window.addEventListener('load', () => sequence.push('load:' + document.readyState));
</script>
<script defer src="defer.js"></script>
<script src="asset.js"></script>
<script>sequence.push('end:' + document.readyState)</script>
</body></html>"""

PROBE_PAGE = """(() => {
  const el = document.getElementById('fixture');
  const input = new DOMRect(2, 3, -5, 8), clone = DOMRect.fromRect(input);
  const point = DOMPoint.fromPoint({x: 2, y: -3});
  const params = new URLSearchParams('?a=1&b=2'), entries = params.entries();
  const first = entries.next().value;
  params.append('c', '3');
  const next = entries.next().value, appended = entries.next().value;
  const blob = new Blob(['hello', '!']);
  blob.text().then(text => globalThis.n4Text = text);
  const target = new EventTarget(), log = globalThis.n4Events = [];
  target.addEventListener('n4', function (event) {
    log.push(event.target === target && event.currentTarget === this);
    event.preventDefault();
    queueMicrotask(() => log.push('queued'));
    target.dispatchEvent(new Event('nested'));
  }, {once: true});
  target.addEventListener('nested', e => log.push(e.type));
  Promise.resolve().then(() => log.push('promise'));
  log.push(target.dispatchEvent(new Event('n4', {cancelable:true})));
  log.push(target.dispatchEvent(new Event('n4')));
  return JSON.stringify({
    title:document.title, ready:document.readyState, cookie:document.cookie,
    nodes:[document.documentElement.tagName, document.body.tagName, el.tagName,
           el.getAttribute('data-count'), el.textContent, el === document.getElementById('fixture')],
    scripts:globalThis.sequence, event:log, blobSize:blob.size,
    values:[first, next, appended, entries.next().done, params.toString()],
    geometry:[input instanceof DOMRectReadOnly, clone !== input, clone.left, clone.right,
              point.x, point.y, point.z, point.w, point instanceof DOMPointReadOnly]
  });
})()"""


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def do_GET(self):
        if self.path == "/start":
            self.send_response(302)
            self.send_header("Location", "/dir/page")
            self.send_header("Set-Cookie", "visible=1; Path=/")
            self.send_header("Set-Cookie", "internal=1; Path=/; HttpOnly")
            self.end_headers()
            return
        if self.path not in ("/dir/page", "/dir/asset.js", "/dir/defer.js"):
            self.send_error(404)
            return
        if set(self.headers.get("Cookie", "").split("; ")) != {"visible=1", "internal=1"}:
            self.send_error(403, "redirect or subresource cookie lost")
            return
        if self.path.endswith(".js"):
            body = b"sequence.push('asset:' + document.getElementById('fixture').textContent)"
            if self.path.endswith("defer.js"):
                body = b"sequence.push('defer:' + document.readyState)"
            mime = "text/javascript"
        else:
            body = HTML
            mime = "text/html"
        self.send_response(200)
        self.send_header("Content-Type", mime + ";charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


@contextmanager
def fixture():
    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        runner = threading.Thread(target=server.serve_forever)
        runner.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/start"
        finally:
            server.shutdown()
            runner.join()


def probe(page, url, reflection):
    page.goto(url)
    result = json.loads(page.evaluate(PROBE_PAGE))
    after = json.loads(page.evaluate("JSON.stringify(n4Events)"))
    deadline = monotonic() + 5
    while True:
        text = json.loads(page.evaluate("JSON.stringify(globalThis.n4Text ?? null)"))
        if text is not None:
            break
        if monotonic() >= deadline:
            raise TimeoutError("Blob.text() did not resolve")
        sleep(0.01)
    return {
        "page": result,
        "after": after,
        "text": text,
        "interfaces": json.loads(page.evaluate(reflection)),
    }


def chrome(executable, version, reflection, url):
    from playwright.sync_api import sync_playwright

    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=str(executable.resolve()))
        try:
            if browser.version != version:
                raise ValueError(f"expected {version}, got {browser.version}")
            page = browser.new_page()
            return probe(page, url, reflection)
        finally:
            browser.close()


def host(idl, url):
    from pyv8c import Browser

    with Browser(idl_path=idl) as browser:
        page = browser.new_profile().new_page()
        print(json.dumps(probe(page, url, sys.stdin.read())))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--idl", type=Path, required=True)
    parser.add_argument("--chrome", type=Path, help="Capture a fresh local reference")
    parser.add_argument("--python", type=Path, help="Use pyv8c installed in this interpreter")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if not args.chrome and not args.python:
        parser.error("expected --chrome or --python")
    with ZipFile(args.idl) as archive:
        exposure = json.loads(archive.read("exposure.json"))
    version = exposure["chromium_version"]
    realm = next(r for r in exposure["bindings"]["realms"] if r["name"] == "Window")
    names = list(realm["interfaces"])
    sys.path.insert(0, str(ROOT))
    from tools.environment.compare import PROBE

    reflection = f"{PROBE}({json.dumps(names)})"
    folder = args.output / version
    folder.mkdir(parents=True, exist_ok=True)
    reference = folder / "chrome.json"
    with fixture() as url:
        if args.chrome:
            data = chrome(args.chrome, version, reflection, url)
            if set(data["interfaces"]) != set(names):
                raise ValueError("Chrome exposure differs from archive")
            reference.write_text(json.dumps(data), encoding="utf-8")
            print(version, len(names), "interfaces", data["page"], data["after"])
        if not args.python:
            return
        expected = json.loads(reference.read_text(encoding="utf-8"))
        result = subprocess.run(
            [
                str(args.python.resolve()),
                "-I",
                "-X",
                "utf8",
                __file__,
                "host",
                str(args.idl.resolve()),
                url,
            ],
            input=reflection,
            text=True,
            encoding="utf-8",
            stdout=subprocess.PIPE,
            timeout=60,
            check=True,
        )
    actual = json.loads(result.stdout)
    (folder / f"host-{args.python.parents[1].name}.json").write_text(
        json.dumps(actual), encoding="utf-8"
    )
    diffs = [
        name for name in names if actual["interfaces"].get(name) != expected["interfaces"][name]
    ]
    if actual != expected:
        for key in ("page", "after", "text"):
            if actual[key] != expected[key]:
                print(key, "Chrome", expected[key], "Host", actual[key])
        raise SystemExit(f"{version}: {len(diffs)} differing interfaces: {diffs[:20]}")
    print(f"{version}: {len(names)} interfaces, navigation, DOM, geometry and events matched")


if __name__ == "__main__":
    if sys.argv[1:2] == ["host"]:
        host(*sys.argv[2:])
    else:
        main()
