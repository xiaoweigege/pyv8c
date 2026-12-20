"""消费已构建的原生 SDK，生成独立双模式 wheel；不递归构建原生工程。"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--python", type=Path, required=True)
    parser.add_argument("--build", type=Path, required=True)
    parser.add_argument(
        "--idl-version", help="Chromium version from idls/ (default: idls/default.txt)"
    )
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    sdk, build = args.sdk.resolve(), args.build.resolve()
    archives = root / "idls"
    idl_version = args.idl_version
    if idl_version is None:
        idl_version = (archives / "default.txt").read_text(encoding="ascii").strip()
    if not re.fullmatch(r"[0-9]+(?:\.[0-9]+){3}", idl_version):
        parser.error("expected a four-part Chromium version")
    idl_path = archives / f"{idl_version}.zip"
    if not idl_path.is_file():
        parser.error(f"missing IDL archive: {idl_path}")
    with zipfile.ZipFile(idl_path) as archive:
        manifest = json.loads(archive.read("manifest.json"))
    if (
        manifest["format"],
        manifest["version"],
        manifest.get("sources", {}).get("chromium_version"),
    ) != (
        "pyv8c.idl",
        3,
        idl_version,
    ):
        parser.error(f"incompatible or mislabeled IDL archive: {idl_path}")
    resources = {
        "idl/idl.zip": idl_path,
        "envs/default.json": root / "envs" / f"{idl_version}.json",
    }
    hashes = {
        name: hashlib.sha256(path.read_bytes()).hexdigest() for name, path in resources.items()
    }
    verification = sdk.parent / "verification.json"
    if verification.is_file():
        evidence = json.loads(verification.read_text(encoding="utf-8-sig"))
        if not evidence.get("tests_passed"):
            raise RuntimeError("原生 SDK 验收未完成，请先等待 verify.ps1 成功结束")
        for name, path in resources.items():
            if evidence["hashes"].get(str(path), "").lower() != hashes[name]:
                raise RuntimeError(f"{path} 与 SDK 验收记录不符，请重新运行 verify.ps1")
        expected = evidence.get("hashes", {}).get(str(sdk / "pyv8c_runtime.dll"))
        if (
            not expected
            or expected.lower()
            != hashlib.sha256((sdk / "pyv8c_runtime.dll").read_bytes()).hexdigest()
        ):
            raise RuntimeError("Host DLL 已改变，不能打包未重新验收的 SDK")
    else:
        subprocess.run(
            [sys.executable, "-m", "tools.environment.verify", "--version", idl_version],
            cwd=root,
            check=True,
        )
    build.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=build, prefix="wheel-") as directory:
        stage = Path(directory)
        source = root / "src/pyv8c"
        shutil.copytree(
            source,
            stage / "src/pyv8c",
            ignore=shutil.ignore_patterns("__pycache__", "*.pyc", "*.dll", "icudtl.dat"),
        )
        shutil.copy2(root / "LICENSE", stage / "LICENSE")
        # License assets still live with the legacy source tree. Package them
        # from there without duplicating the archived texts at repository root.
        shutil.copy2(root / "legacy/THIRD_PARTY_NOTICES.md", stage / "THIRD_PARTY_NOTICES.md")
        shutil.copytree(root / "legacy/third_party_licenses", stage / "third_party_licenses")
        project = (root / "pyproject.toml").read_text(encoding="utf-8")
        project = project.replace(
            "src/rust/pyv8c/Cargo.toml", (root / "src/rust/pyv8c/Cargo.toml").as_posix()
        )
        (stage / "pyproject.toml").write_text(project, encoding="utf-8")
        package = stage / "src/pyv8c"
        for name, path in resources.items():
            (package / name).parent.mkdir(exist_ok=True)
            shutil.copyfile(path, package / name)
        for name in ("pyv8c_runtime.dll", "icudtl.dat"):
            shutil.copy2(sdk / name, package / name)
            hashes[name] = hashlib.sha256((sdk / name).read_bytes()).hexdigest()
        if not (sdk / "pyv8c_runtime.lib").is_file():
            raise FileNotFoundError("Host SDK import library missing")
        env = os.environ.copy()
        env["PYV8C_RUNTIME_SDK"] = str(sdk)
        env["PYO3_PYTHON"] = str(args.python.resolve())
        env["CARGO_TARGET_DIR"] = str(build / "python-target")
        version = subprocess.check_output(["maturin", "--version"], text=True).strip()
        if version != "maturin 1.14.1":
            raise RuntimeError(f"需要锁定构建工具 maturin 1.14.1，当前 {version}")
        subprocess.run(
            [
                "maturin",
                "build",
                "--locked",
                "--release",
                "--interpreter",
                str(args.python.resolve()),
                "--out",
                str(build / "wheels"),
            ],
            cwd=stage,
            env=env,
            check=True,
        )
    wheels = list((build / "wheels").glob("pyv8c-*-cp315-abi3.abi3t-win_amd64.whl"))
    if len(wheels) != 1:
        raise AssertionError(f"双模式 wheel 不唯一: {wheels}")
    with zipfile.ZipFile(wheels[0]) as archive:
        names = archive.namelist()
        if any(not n.startswith(("pyv8c/", "pyv8c-")) or "legacy/" in n for n in names):
            raise AssertionError("wheel 含非正式包路径")
        expected = {
            "pyv8c/" + path.name for path in source.iterdir() if path.suffix in (".py", ".pyi")
        }
        expected.update({"pyv8c/py.typed", "pyv8c/_pyv8c.pyd"})
        expected.update("pyv8c/" + name for name in hashes)
        actual = [name for name in names if name.startswith("pyv8c/") and not name.endswith("/")]
        if sorted(actual) != sorted(expected):
            raise AssertionError(f"wheel 文件清单不匹配: {expected.symmetric_difference(actual)}")
        for name in hashes:
            assert hashlib.sha256(archive.read("pyv8c/" + name)).hexdigest() == hashes[name]
        if any(name.endswith(".window") for name in names):
            raise AssertionError("obsolete Window cache in wheel")
        required = {
            "pyv8c/_pyv8c.pyd",
            "pyv8c/pyv8c_runtime.dll",
            "pyv8c/icudtl.dat",
        }
        if not required.issubset(names):
            raise AssertionError("wheel 中的原生组件名称或组成不符合预期")
    (build / "python-build.json").write_text(
        json.dumps(
            dict(
                schema=1,
                idl_version=idl_version,
                wheel=str(wheels[0]),
                sha256=hashlib.sha256(wheels[0].read_bytes()).hexdigest(),
                pyo3="0.30.1",
                maturin=version,
                abi="cp315-abi3.abi3t",
                sdk=str(sdk),
                hashes=hashes,
            ),
            indent=2,
        ),
        encoding="utf-8",
    )
    print(wheels[0])


if __name__ == "__main__":
    main()
