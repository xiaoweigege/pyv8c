"""Prove a Rust-only binding change by measuring a real, isolated Ninja rebuild.

Example: python src/tests/incremental.py --build-directory build/point-probe
Only logs and JSON are kept. No source or object file in the user's build is touched.
"""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

SRC = Path(__file__).resolve().parents[1]
REPO = SRC.parent


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def stage(directory):
    src = directory / SRC.name
    src.mkdir()
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copy2(REPO / name, directory / name)
    for name in ("CMakeLists.txt", "verify.ps1"):
        shutil.copy2(SRC / name, src / name)
    for name in ("abi", "cmake", "cpp", "rust", "tests"):
        shutil.copytree(
            SRC / name, src / name, ignore=shutil.ignore_patterns("__pycache__", "target")
        )
    for folder in ("idls", "envs"):
        shutil.copytree(REPO / folder, directory / folder)
    (directory / "tools").mkdir()
    shutil.copy2(REPO / "tools/isolate_std.cmake", directory / "tools")
    # Install the probe BEFORE either build, preserving the original test suite.
    # Only the input value passed via the environment changes between runs.
    tests = src / "tests/bindings.cpp"
    hook = "    TestEffects(bindings, a);"
    template = tests.read_text(encoding="utf-8")
    if template.count(hook) != 1:
        raise ValueError("could not find the isolated bindings test hook")
    probe = '    Check(a, "(() => {const p = new DOMPoint(); p.x = 5; return p.x})()", std::getenv("POINT_PROBE"));'
    tests.write_text(
        "#include <cstdlib>\n" + template.replace(hook, probe + "\n" + hook), encoding="utf-8"
    )
    return src


def run(command, log, timeout, **env):
    start = time.perf_counter()
    with log.open("wb") as output:
        result = subprocess.run(
            command,
            env={**os.environ, **env},
            stdout=output,
            stderr=subprocess.STDOUT,
            timeout=timeout,
        )
    if result.returncode:
        raise RuntimeError(f"{command[0]} failed ({result.returncode}): {log}")
    return time.perf_counter() - start


def rebuild(src, args, label, expected):
    build = src.parent / "native"
    output = args.build_directory
    seconds = run(
        [
            "pwsh",
            "-NoProfile",
            "-File",
            src / "verify.ps1",
            "-CompileOnly",
            "-BuildDirectory",
            build,
            "-V8Root",
            args.v8_root,
        ],
        output / f"{label}.log",
        args.timeout,
    )
    run(
        [
            "ctest",
            "--test-dir",
            build,
            "-R",
            "^bindings-",
            "--no-tests=error",
            "--output-on-failure",
        ],
        output / f"{label}-tests.log",
        args.timeout,
        POINT_PROBE=expected,
    )
    record = (build / ".ninja_log").read_bytes()
    (output / f"{label}.ninja_log").write_bytes(record)
    return record, {
        "build_seconds": seconds,
        "observed_setter": int(expected),
        "point_sha256": digest(src / "rust/web/src/point.rs"),
        "rust_sha256": digest(build / "bindings.lib"),
        "executable_sha256": digest(build / "bindings_test.exe"),
    }


def probe(directory, args):
    src = stage(directory)
    before, initial = rebuild(src, args, "cold", "5")
    point = src / "rust/web/src/point.rs"
    raw = point.read_bytes()
    match = b"self.x = value;"
    if raw.count(match) != 1:
        raise ValueError("setter implementation changed; update the isolated probe")
    point.write_bytes(raw.replace(match, b"self.x = value + 1.0;"))
    after, changed = rebuild(src, args, "member", "6")
    if not after.startswith(before):
        raise RuntimeError("Ninja log reset during isolated build; no incrementality evidence")
    targets = [
        line.split("\t")[3].replace(chr(92), "/")
        for line in after[len(before) :].decode().splitlines()
    ]
    objects = [target for target in targets if target.lower().endswith((".obj", ".o"))]
    report = {"initial": initial, "modified": changed, "outputs": targets, "cpp_rebuilt": objects}
    if any(
        initial[key] == changed[key] for key in ("point_sha256", "rust_sha256", "executable_sha256")
    ):
        raise RuntimeError(f"the change did not reach the executable: {report}")
    if objects or not {"bindings.lib", "bindings_test.exe"}.issubset(
        {Path(t).name for t in targets}
    ):
        raise RuntimeError(f"unexpected compilation graph: {report}")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-directory", type=Path, required=True)
    parser.add_argument("--v8-root", type=Path, default=REPO / "build/v8-sdk/versions/15.4.68/v8")
    parser.add_argument(
        "--timeout", type=int, default=900, help="per build or CTest invocation, seconds"
    )
    args = parser.parse_args()
    os.environ.setdefault("CMAKE_BUILD_PARALLEL_LEVEL", "1")
    os.environ.setdefault("CARGO_BUILD_JOBS", "1")
    args.build_directory = args.build_directory.resolve()
    args.v8_root = args.v8_root.resolve(strict=True)
    if args.build_directory.is_relative_to(SRC):
        parser.error("choose a probe build directory outside the sources")
    args.build_directory.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="probe-", dir=args.build_directory) as temp:
        report = probe(Path(temp), args)
    log = args.build_directory / "incremental.json"
    log.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(log)


if __name__ == "__main__":
    main()
