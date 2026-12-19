"""同一个离线 fixture，串行运行原生与明确指定的本机 Chrome。"""

import argparse
import functools
import hashlib
import json
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from playwright.sync_api import sync_playwright
from pyv8c import Browser


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--chrome", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--idl", type=Path)
    parser.add_argument("--environment", type=Path)
    args = parser.parse_args()
    fixture = Path(__file__).resolve().parents[1] / "tests/fixtures/execution_fixture.js"
    source = fixture.read_text(encoding="utf-8")
    record = {
        "schema": 1,
        "passed": False,
        "fixture_sha256": hashlib.sha256(fixture.read_bytes()).hexdigest(),
        "chrome_path": str(args.chrome.resolve()),
    }
    try:
        with Browser(idl_path=args.idl, environment=args.environment) as browser:
            record["idl_version"] = browser.idl_version
            page = browser.new_profile().new_page()
            page.evaluate(source)
            deadline = time.monotonic() + 5
            while page.evaluate("executionEvidence.rejection.length") != "1":
                if time.monotonic() >= deadline:
                    raise TimeoutError("native unhandled notification did not finish")
            page.evaluate('rejected.catch(()=>{}); "handled attached"')
            while page.evaluate("globalThis.executionReady === true") != "true":
                if time.monotonic() >= deadline:
                    raise TimeoutError("native rejection notifications did not finish")
            while page.evaluate("!!executionEvidence.clock") != "true":
                if time.monotonic() >= deadline:
                    raise TimeoutError("timer chain did not finish")
            record["native"] = json.loads(page.evaluate("JSON.stringify(executionEvidence)"))
            inside = "globalThis.insideHandled=0; globalThis.insideDone=false; onunhandledrejection=e=>{e.promise.catch(()=>{});insideDone=true}; onrejectionhandled=()=>insideHandled++; Promise.reject('inside'); 'ok'"
            page.evaluate(inside)
            while page.evaluate("insideDone") != "true":
                if time.monotonic() >= deadline:
                    raise TimeoutError("native inside handler did not run")
            record["native_inside_handler"] = page.evaluate("insideHandled")
        # Real Chrome, not Playwright's downloaded Chromium or an Ego profile.
        handler = functools.partial(SimpleHTTPRequestHandler, directory=str(fixture.parent))
        server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(
                    executable_path=str(args.chrome), headless=True
                )
                try:
                    record["chrome_version"] = browser.version
                    if browser.version != record["idl_version"]:
                        raise ValueError(f"Chrome {browser.version} does not match loaded IDL")
                    page = browser.new_page()
                    page_errors = []
                    page.on("pageerror", lambda error: page_errors.append(str(error)))
                    page.goto(f"http://127.0.0.1:{server.server_port}/")
                    page.add_script_tag(url="/execution_fixture.js")
                    page.wait_for_function("executionEvidence.rejection.length === 1", timeout=5000)
                    page.evaluate('rejected.catch(()=>{}); "handled attached"')
                    try:
                        page.wait_for_function("globalThis.executionReady === true", timeout=5000)
                    except Exception:
                        record["chrome_observed"] = page.evaluate(
                            "({evidence:globalThis.executionEvidence,ready:globalThis.executionReady})"
                        )
                        record["chrome_errors"] = page_errors
                        raise
                    page.wait_for_function("!!executionEvidence.clock", timeout=5000)
                    record["chrome"] = page.evaluate("executionEvidence")
                    page.evaluate(inside)
                    page.wait_for_function("insideDone === true", timeout=5000)
                    page.evaluate("new Promise(resolve=>setTimeout(resolve,0))")
                    record["chrome_inside_handler"] = str(page.evaluate("insideHandled"))
                    # Synchronously callable old Realm after document replacement.
                    record["chrome_old_realm"] = page.evaluate("""async () => {
                        const frame = document.createElement('iframe');
                        frame.srcdoc = '<body id="old"><script>const retained=document.body; window.readOld=()=>retained.id;<\\/script>';
                        const loaded = new Promise(resolve => frame.onload=resolve);
                        document.body.appendChild(frame); await loaded;
                        const old = frame.contentWindow.readOld;
                        const next = new Promise(resolve => frame.onload=resolve);
                        frame.srcdoc = '<body id="new">'; await next;
                        const result=old(); frame.remove(); return result;
                    }""")
                finally:
                    browser.close()
        finally:
            server.shutdown()
            server.server_close()
            thread.join()
        if (
            record["native"] != record["chrome"]
            or record["chrome_old_realm"] != "old"
            or record["native_inside_handler"] != record["chrome_inside_handler"]
            or record["native_inside_handler"] != "0"
            or record["native"]["order"] != ["script", "promise", "mutation", "queued", "nested"]
            or record["native"]["dispatch"] != record["chrome"]["dispatch"]
            or record["native"]["ticks"] != record["chrome"]["ticks"]
            or record["native"]["ticks"][:5] != ["first", True, "promise", "microtask", "second"]
        ):
            raise AssertionError("native / Chrome execution evidence differs")
        record["passed"] = True
    except Exception as error:
        record["error"] = repr(error)
        raise
    finally:
        args.output.write_text(json.dumps(record, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
