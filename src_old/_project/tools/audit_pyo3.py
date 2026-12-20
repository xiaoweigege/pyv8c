"""核对最终源码边界和已有验收产物；不代替运行测试。"""

import argparse
import hashlib
import json
import re
import zipfile
from pathlib import Path

from check_layout import main as check_layout


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--build", type=Path, required=True)
    parser.add_argument("--phase", choices=("t0",), default="t0")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    build = args.build.resolve()

    def read(name):
        return json.loads((build / name).read_text(encoding="utf-8-sig"))

    native, package, python, chrome = (
        read(n)
        for n in (
            "verification.json",
            "python-build.json",
            "python-verification.json",
            "chrome-comparison.json",
        )
    )
    assert native["tests_passed"]
    assert native["production_probes_absent"] and not native["python_dependencies_found"]
    for path, expected in native["hashes"].items():
        assert digest(Path(path)) == expected.lower(), path
    assert native["repeat"] >= 5 and native["header_dependencies_verified"]
    log = (build / "Testing/Temporary/LastTest.log").read_bytes()
    counts = re.findall(
        rb"test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
        log,
    )
    # Each CTest run covers both Rust crates plus any empty doctest suites.
    suites = [int(n) for n in counts if int(n)]
    assert len(suites) == 2 * native["repeat"]
    assert all(suites[i : i + 2] == suites[:2] for i in range(0, len(suites), 2))
    assert suites[0] >= 66 and suites[1] >= 9
    for name in ("http-results.json", "websocket-results.json"):
        fixture = read(name)
        assert fixture["passed"] and fixture["fixture_threads_stopped"]
        assert fixture["binary_sha256"] == digest(build / "native_runtime.exe")
        assert fixture["lock_sha256"] == digest(root / "Cargo.lock")
        assert (
            fixture["active_origin_connections_after_exit"]
            == fixture["active_proxy_connections_after_exit"]
            == 0
        )
    assert chrome["fixture_sha256"] == digest(root / "tests/fixtures/execution_fixture.js")
    assert len(python["runs"]) == 2
    cases = []
    for run in python["runs"]:
        output = run["output"]
        names = set(re.findall(r"^tests[/\\]python[/\\].+?::(test_\w+) ", output, re.M))
        assert len(names) >= 58 and f"{len(names)} passed" in output
        assert run["gil_before"] != run["free_threaded"]
        for case in (
            "test_cancel_before_owner_setup",
            "test_retained_result_does_not_retain_closed_profile_loader",
            "test_late_get_cannot_overwrite_newer_fill",
        ):
            assert case in names
        rounds = run["network_rounds"]
        assert len(rounds) >= 5
        for output in rounds:
            count = re.search(r"Ran (\d+) tests", output)
            assert count and int(count[1]) >= 22 and output.strip().endswith("OK")
        cases.append(names)
    assert cases[0] == cases[1]
    assert python["passed"] and chrome["passed"]
    assert package["sha256"] == python["sha256"] == digest(Path(package["wheel"]))
    assert {run["free_threaded"] for run in python["runs"]} == {False, True}
    assert len({run["extension_sha256"] for run in python["runs"]}) == 1
    assert all(
        run["gil_before"] == run["gil_after"] and run["returncode"] == 0 for run in python["runs"]
    )
    with zipfile.ZipFile(package["wheel"]) as wheel:
        names = wheel.namelist()
        module = "pyv8c"
        extension = f"{module}/_pyv8c.pyd"
        assert names.count(extension) == 1
        assert "pyv8c/pyv8c_runtime.dll" in names
        assert [n for n in names if n.endswith(".dll")] == ["pyv8c/pyv8c_runtime.dll"]
        assert [n for n in names if n.endswith(".pyd")] == [extension]
        assert all(n.startswith(("pyv8c/", "pyv8c-")) and "legacy/" not in n for n in names)
        assert "pyv8c/py.typed" in names and "pyv8c/_pyv8c.pyi" in names
        assert any(n.endswith("/licenses/THIRD_PARTY_NOTICES.md") for n in names)
        assert all(run["abi"] == module + "._pyv8c" for run in python["runs"])
        extension_hash = hashlib.sha256(wheel.read(extension)).hexdigest()
        assert extension_hash == python["runs"][0]["extension_sha256"]
        for name, expected in package["hashes"].items():
            assert hashlib.sha256(wheel.read(module + "/" + name)).hexdigest() == expected
        assert not any(
            "/__pycache__/" in name or name.endswith(("/_ffi.py", "/api.py")) for name in names
        )
    for name in (
        "src/cpp/python",
        "src/pyv8c/_ffi.py",
        "src/pyv8c/api.py",
    ):
        assert not (root / name).exists(), name
    python_source = list((root / "src/pyv8c").rglob("*.py"))
    assert all("ctypes" not in path.read_text(encoding="utf-8") for path in python_source)
    assert not list((root / "src/pyv8c").rglob("*.dll"))
    assert Path(package["sdk"]).resolve() == (build / "production").resolve()
    for name, expected in package["hashes"].items():
        if name.endswith((".dll", ".dat")):
            assert digest(build / "production" / name) == expected
        else:
            resource = {"idl/idl.zip": "idls", "envs/default.json": "envs"}[name]
            assert (
                digest(root / resource / (package["idl_version"] + Path(name).suffix)) == expected
            )
    check_layout()
    checks = [
        "source boundaries",
        "native hashes",
        "same abi3t wheel and extension",
        "unchanged GIL",
        "no ctypes fallback",
        "Chrome fixture",
        "document references",
    ]
    checks.extend(
        [
            f"{sum(suites[:2])} Rust tests x {native['repeat']}",
            f"{len(cases[0])} installed tests per mode",
            "HTTP and WebSocket teardown",
            "public package and licenses",
            "five network rounds per mode",
        ]
    )
    result = dict(schema=2, phase=args.phase, passed=True, checks=checks)
    (build / "pyo3-audit.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    print(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    main()
