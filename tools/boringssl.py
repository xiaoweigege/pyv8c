"""Build the locked btls-sys libraries once for the Windows release targets."""

import hashlib
import json
import msvcrt
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from fetch_rust import REVISION, TARGET


def check_cache(dest: Path) -> Path:
    for name in (
        "lib/ssl.lib",
        "lib/crypto.lib",
        "include/openssl/ssl.h",
        "include/openssl/x509v3.h",
    ):
        path = dest / name
        if not path.is_file() or not path.stat().st_size:
            raise RuntimeError(
                f"Incomplete BoringSSL cache, rebuild {dest}: missing or empty {name}"
            )
    return dest


def prepare(target: Path) -> Path:
    # btls-sys copies the entire checkout, including non-buildable documents
    # that Windows may refuse to copy. Export the pinned gitlink separately;
    # leave patching, CMake options and compilation to the crate itself.
    cargo = ["cargo", "--locked", "--offline"]
    metadata = json.loads(
        subprocess.check_output(
            [*cargo, "metadata", "--format-version", "1", "--filter-platform", TARGET]
        )
    )
    (package,) = (p for p in metadata["packages"] if p["name"] == "btls-sys")
    crate = Path(package["manifest_path"]).parent
    git = ["git", "-C", crate]
    head = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
    link = subprocess.check_output([*git, "ls-tree", "HEAD", "deps/boringssl"], text=True)
    if not package["source"].endswith("#" + head) or link.split() != [
        "160000",
        "commit",
        REVISION,
        "deps/boringssl",
    ]:
        raise RuntimeError(
            "btls-sys or its BoringSSL gitlink does not match the locked build inputs"
        )
    flags = [
        os.getenv(k)
        for k in (
            "VCToolsVersion",
            "WindowsSDKVersion",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS",
            "RUSTFLAGS",
            "CFLAGS",
            "CXXFLAGS",
            "CL",
        )
    ]
    build_id = (
        TARGET,
        package["id"],
        REVISION,
        flags,
        hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
    )
    key = hashlib.sha256(json.dumps(build_id).encode()).hexdigest()[:16]
    dest = target.resolve() / "boringssl" / key
    for var in os.environ:
        if var.startswith(("BORING_BSSL_", "HOST_BORING_BSSL_", "TARGET_BORING_BSSL_")):
            if var != "BORING_BSSL_PATH" or Path(os.environ[var]).resolve() != dest:
                raise RuntimeError(f"Unset {var} before using the locked BoringSSL build")
    if dest.is_dir():
        return check_cache(dest)

    dest.parent.mkdir(parents=True, exist_ok=True)
    # The Cargo lock does not protect copying the libraries out of OUT_DIR.
    with (
        (dest.parent / "prepare.lock").open("a+b") as lock,
        tempfile.TemporaryDirectory(dir=dest.parent) as tmp,
    ):
        msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        if dest.is_dir():
            return check_cache(dest)
        work = Path(tmp)
        source = work / "source"
        source.mkdir()
        subprocess.run(
            ["git", "-C", crate / "deps/boringssl", "archive", "-o", work / "src.tar", REVISION],
            check=True,
        )
        subprocess.run(["tar", "-xf", work / "src.tar", "-C", source], check=True)
        env = dict(os.environ, BORING_BSSL_SOURCE_PATH=str(source), CMAKE_GENERATOR="Ninja")
        env.pop("BORING_BSSL_PATH", None)
        messages = subprocess.check_output(
            [
                *cargo,
                "build",
                "--release",
                "-p",
                "btls-sys",
                "--target-dir",
                target,
                "--message-format=json-render-diagnostics",
            ],
            env=env,
        )
        (out,) = (
            Path(m["out_dir"])
            for m in map(json.loads, messages.splitlines())
            if m["reason"] == "build-script-executed" and m["package_id"] == package["id"]
        )
        staged = work / "staged"
        (staged / "lib").mkdir(parents=True)
        for name in ("ssl.lib", "crypto.lib"):
            shutil.copyfile(out / "build" / name, staged / "lib" / name)
        shutil.copytree(source / "include", staged / "include")
        check_cache(staged).rename(dest)
    return dest


if __name__ == "__main__":
    print(prepare(Path(sys.argv[1])))
