"""Measure Window creation, first use, forced reflection and navigation separately."""

import json
import sys
from pathlib import Path
from time import perf_counter_ns
from zipfile import ZipFile

from pyv8c import Browser


def main():
    root = Path(__file__).resolve().parents[2]
    samples = []
    with Browser() as browser:
        with ZipFile(root / "idls" / f"{browser.idl_version}.zip") as archive:
            env = json.loads(archive.read("exposure.json"))
        window = next(r for r in env["bindings"]["realms"] if r["name"] == "Window")
        names = list(window["interfaces"])
        reflect = f"""{json.dumps(names)}.reduce((n, name) => {{
          const value = Object.getOwnPropertyDescriptor(globalThis, name)?.value;
          return n + (value?.prototype ? Reflect.ownKeys(value.prototype).length : 0);
        }}, 0)"""
        profile = browser.new_profile()
        for _ in range(12):
            start = perf_counter_ns()
            page = profile.new_page()
            created = perf_counter_ns()
            first = page.evaluate("HTMLButtonElement.prototype.constructor === HTMLButtonElement")
            touched = perf_counter_ns()
            count = page.evaluate(reflect)
            scanned = perf_counter_ns()
            page.goto("about:blank")
            replaced = perf_counter_ns()
            page.close()
            if first != "true" or not int(count):
                raise ValueError((first, count))
            samples.append(
                dict(
                    create=(created - start) / 1e6,
                    first=(touched - created) / 1e6,
                    reflect=(scanned - touched) / 1e6,
                    total=(scanned - start) / 1e6,
                    replace=(replaced - scanned) / 1e6,
                    keys=int(count),
                )
            )
    print(json.dumps(dict(gil=sys._is_gil_enabled(), samples=samples)))


if __name__ == "__main__":
    main()
