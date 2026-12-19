"""Compare the installed Window interface surface with a matching local Chrome."""
import argparse
import json
from zipfile import ZipFile
import subprocess
import sys
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
PROBE = """(names => {
    const describe = (obj, ctor) => Reflect.ownKeys(obj).map(key => {
        const d = Object.getOwnPropertyDescriptor(obj, key);
        const fn = f => typeof f === "function" ? [f.name, f.length] : null;
        let detail = null;
        if (key === Symbol.unscopables)
            detail = [Object.getPrototypeOf(d.value) === null, Object.entries(d.value),
                      describe(d.value)];
        else if (key === Symbol.toStringTag) detail = d.value;
        else if (key === "constructor") detail = d.value === ctor;
        else if (key === Symbol.iterator || key === Symbol.asyncIterator)
            detail = [d.value === obj[d.value?.name], d.value === Array.prototype.values];
        else if (["entries", "keys", "values", "forEach"].includes(key))
            detail = d.value === Array.prototype[key];
        return [String(key), d.enumerable, d.configurable, d.writable,
                fn(d.value), fn(d.get), fn(d.set), detail];
    });
    const result = {};
    for (const name of names) {
        const ctor = Object.getOwnPropertyDescriptor(globalThis, name)?.value;
        if (!ctor) continue;
        const proto = ctor.prototype;
        const parent = proto && Object.getPrototypeOf(proto);
        result[name] = [parent && Object.getOwnPropertyDescriptor(parent, Symbol.toStringTag)?.value,
                        describe(ctor), proto && describe(proto, ctor)];
    }
    const wp = Object.getPrototypeOf(Window.prototype);
    result.WindowProperties = [Object.getPrototypeOf(wp) === EventTarget.prototype, null, describe(wp)];
    return JSON.stringify(result);
})"""


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--chrome", required=True, type=Path)
    parser.add_argument("--python", type=Path, default=Path(sys.executable),
                        help="Python interpreter with the target pyv8c package installed")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--idl", type=Path, help="Override the installed IDL archive")
    parser.add_argument("--environment", type=Path, help="Override the installed environment")
    args = parser.parse_args()
    version = (ROOT / "idls/default.txt").read_text().strip()
    with ZipFile(args.idl or ROOT / "idls" / f"{version}.zip") as archive:
        env=json.loads(archive.read("exposure.json"))
    version = env["chromium_version"]
    options = {key: str(path.resolve()) for key, path in
               (("idl_path", args.idl), ("environment", args.environment)) if path is not None}
    realm = next(r for r in env["bindings"]["realms"] if r["name"] == "Window")
    names = list(realm["interfaces"])
    source = f"{PROBE}({json.dumps(names)})"
    args.output.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as pw:
        chrome = pw.chromium.launch(executable_path=str(args.chrome.resolve()))
        try:
            if chrome.version != version:
                raise ValueError(f"expected Chrome {version}, got {chrome.version}")
            page = chrome.new_page()
            page.route("**/*", lambda r: r.fulfill(content_type="text/html", body="<!doctype html>"))
            page.goto("http://127.0.0.1/")
            expected = json.loads(page.evaluate(source))
        finally:
            chrome.close()
    runner = """import sys, json
from pyv8c import Browser
with Browser(**json.loads(sys.argv[1])) as browser:
    assert browser.idl_version == sys.argv[2]
    page = browser.new_profile().new_page()
    print(page.evaluate(sys.stdin.read()))
"""
    actual = json.loads(subprocess.run(
        [str(args.python.resolve()), "-X", "utf8", "-c", runner, json.dumps(options), version], input=source,
        encoding="utf8", stdout=subprocess.PIPE, check=True, timeout=60,
    ).stdout)
    for label, data in (("chrome", expected), ("host", actual)):
        (args.output / f"{label}.json").write_text(json.dumps(data), encoding="utf8")
    differences = [n for n in names if n not in expected or expected[n] != actual.get(n)]
    if differences:
        raise SystemExit(f"{len(differences)} differing interfaces: {differences[:20]}")
    print(f"Chrome {version}: {len(names)} Window interfaces matched")


if __name__ == "__main__":
    main()
