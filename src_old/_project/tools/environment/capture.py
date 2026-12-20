"""Capture main-world Web IDL surfaces in a fresh local browser."""

import argparse
import hashlib
import json
import subprocess
from pathlib import Path

from playwright.sync_api import sync_playwright

from tools.idl.package import load, runtime_package


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("chrome", "idl"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--output", type=Path, help="Default: envs/<Chromium version>.json")
    parser.add_argument(
        "--raw-output", type=Path, help="Also save the two uncompressed probe results"
    )
    args = parser.parse_args()
    manifest, idl = load(args.idl)
    version = manifest["sources"]["chromium_version"]
    output = args.output or Path(__file__).resolve().parents[2] / "envs" / f"{version}.json"
    if args.runtime.resolve() in (
        args.chrome.resolve(),
        args.idl.resolve(),
        output.resolve(),
        args.raw_output and args.raw_output.resolve(),
    ):
        parser.error("runtime output collision")
    if output.resolve() in (args.idl.resolve(), args.chrome.resolve()):
        parser.error("output would overwrite an input")
    if args.raw_output and args.raw_output.resolve() in (
        output.resolve(),
        args.idl.resolve(),
        args.chrome.resolve(),
    ):
        parser.error("raw output would overwrite another file")
    names = {i["name"]: i["parent"] for i in idl["interfaces"] if i["kind"] != "mixin"}
    probe = Path(__file__).with_name("probe.js").read_text(encoding="utf-8")
    origin = "http://127.0.0.1/"
    with sync_playwright() as pw:
        browser = pw.chromium.launch(
            executable_path=args.chrome.resolve(), headless=True, timeout=120000
        )
        try:
            page = browser.new_page()
            page.route(
                "**/*",
                lambda r: (
                    r.fulfill(content_type="text/html", body="<!doctype html>")
                    if r.request.url == origin
                    else r.abort()
                ),
            )
            page.goto(origin)
            session = page.context.new_cdp_session(page)
            info = session.send("Browser.getVersion")
            if browser.version != version or info["product"] != "Chrome/" + version:
                raise ValueError(info)
            window = page.evaluate(probe, names)
            with page.expect_worker() as event:
                page.evaluate(
                    "() => { globalThis.worker = new Worker(URL.createObjectURL(new Blob(['onmessage=()=>{}'], {type:'text/javascript'}))) }"
                )
            worker = event.value.evaluate(probe, names)
            settings = page.evaluate(
                Path(__file__).with_name("settings.js").read_text(encoding="utf-8")
            )
        finally:
            browser.close()
    with args.chrome.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    environment = dict(
        format="pyv8c-exposure",
        schema_version=1,
        chromium_version=version,
        capture=dict(
            product=info["product"],
            revision=info["revision"],
            js_version=info["jsVersion"],
            executable_sha256=digest,
            origin=origin,
            headless=True,
        ),
        bindings=dict(idl_sha256=manifest["idl_sha256"], realms=[window, worker]),
    )
    if args.raw_output:
        args.raw_output.parent.mkdir(parents=True, exist_ok=True)
        args.raw_output.write_text(
            json.dumps([window, worker], ensure_ascii=False), encoding="utf-8"
        )
    packed = subprocess.check_output(
        [
            "cargo",
            "run",
            "--locked",
            "--quiet",
            "-p",
            "pyv8c-idl",
            "--example",
            "inspect",
            "--",
            args.idl.resolve(),
            "--compact",
        ],
        cwd=Path(__file__).resolve().parents[2],
        input=json.dumps(environment, allow_nan=False).encode(),
    )
    output.parent.mkdir(parents=True, exist_ok=True)
    args.runtime.parent.mkdir(parents=True, exist_ok=True)
    args.runtime.write_bytes(runtime_package(args.idl, json.loads(packed)))
    output.write_text(json.dumps(settings, ensure_ascii=False, indent=2) + "\n", encoding="utf8")
    print(output, info["product"], [(r["name"], len(r["interfaces"])) for r in (window, worker)])


if __name__ == "__main__":
    main()
