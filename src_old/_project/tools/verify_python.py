"""两个解释器使用同一正式 DLL，各在独立且有总超时的进程中验收。"""

import argparse
import hashlib
import json
import os
import subprocess
import time
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--python", type=Path, action="append", required=True)
    parser.add_argument("--wheel", type=Path, required=True)
    parser.add_argument("--network-rounds", type=int, default=0, choices=range(0, 21))
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    env = os.environ.copy()
    for key in ("PYTHONPATH", "PYTHON_GIL", "PYV8C_RUNTIME_LIBRARY"):
        env.pop(key, None)
    record = {
        "schema": 2,
        "passed": False,
        "wheel": str(args.wheel.resolve()),
        "sha256": hashlib.sha256(args.wheel.read_bytes()).hexdigest(),
        "runs": [],
    }
    try:
        # Check the Python boundary before validating the installed wheel.
        for arguments in (
            ["check", str(root / "src/pyv8c"), str(root / "tests/python")],
            ["format", "--check", str(root / "src/pyv8c"), str(root / "tests/python")],
        ):
            subprocess.run(["ruff", *arguments], env=env, check=True, timeout=30)
        modes = set()
        for interpreter in args.python:
            environment = args.output.resolve().parent / (
                "verify-" + interpreter.parent.parent.name
            )
            subprocess.run(
                ["uv", "venv", "--python", str(interpreter.resolve()), str(environment)],
                env=env,
                check=True,
                timeout=30,
            )
            installed = environment / "Scripts/python.exe"
            subprocess.run(
                [
                    "uv",
                    "pip",
                    "install",
                    "--python",
                    str(installed),
                    "--reinstall",
                    "--no-deps",
                    str(args.wheel.resolve()),
                ],
                env=env,
                check=True,
                timeout=30,
            )
            # Offline IDL tests import the repository tools and use pytest fixtures.
            subprocess.run(
                ["uv", "pip", "install", "--python", str(installed), "pytest>=9,<10"],
                env=env,
                check=True,
                timeout=60,
            )
            info = subprocess.run(
                [
                    str(interpreter.resolve()),
                    "-c",
                    "import json,sys,sysconfig;print(json.dumps({'version':sys.version,'gil':sys._is_gil_enabled(),'free_threaded':bool(sysconfig.get_config_var('Py_GIL_DISABLED'))}))",
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=10,
                check=True,
            )
            metadata = json.loads(info.stdout)
            modes.add(metadata["free_threaded"])
            inspection = subprocess.run(
                [
                    str(installed),
                    "-c",
                    "import json,sys,hashlib,pathlib; before=sys._is_gil_enabled();import pyv8c,pyv8c._pyv8c as n;p=pathlib.Path(n.__file__);print(json.dumps({'gil_before':before,'gil_after':sys._is_gil_enabled(),'extension':str(p),'extension_sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'abi':n.__name__}))",
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=10,
                check=True,
            )
            metadata.update(json.loads(inspection.stdout))
            if metadata["gil_before"] != metadata["gil_after"]:
                raise AssertionError("导入 PyO3 后 GIL 状态改变")
            command = [
                str(installed),
                "-m",
                "pytest",
                "-v",
                "tests/python",
            ]
            start = time.monotonic()
            process = subprocess.Popen(
                command,
                cwd=root,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
            entry = {"interpreter": str(interpreter.resolve()), **metadata}
            record["runs"].append(entry)
            try:
                output, _ = process.communicate(timeout=120)
            except subprocess.TimeoutExpired:
                entry["timeout"] = True
                cleanup = subprocess.run(
                    ["taskkill", "/PID", str(process.pid), "/T", "/F"],
                    capture_output=True,
                    text=True,
                    timeout=10,
                )
                entry["cleanup_status"] = cleanup.returncode
                entry["cleanup_output"] = cleanup.stdout + cleanup.stderr
                process.communicate(timeout=10)
                raise
            entry.update(
                returncode=process.returncode, elapsed=time.monotonic() - start, output=output
            )
            if process.returncode:
                raise AssertionError(f"Python API tests failed: {interpreter}\n{output}")
            if (
                "Future exception was never retrieved" in output
                or "Exception ignored" in output
                or "ResourceWarning" in output
            ):
                raise AssertionError(f"异步/退出错误不能视为通过:\n{output}")
            entry["network_rounds"] = []
            for _ in range(args.network_rounds):
                check = subprocess.run(
                    [str(installed), "-m", "unittest", "test_network", "test_http_policy", "-v"],
                    cwd=root / "tests/python",
                    env=env,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.STDOUT,
                    text=True,
                    timeout=60,
                )
                entry["network_rounds"].append(check.stdout)
                if (
                    check.returncode
                    or not check.stdout.strip().endswith("OK")
                    or any(
                        warning in check.stdout
                        for warning in (
                            "Exception ignored",
                            "ResourceWarning",
                            "Future exception was never retrieved",
                        )
                    )
                ):
                    raise AssertionError(check.stdout)
        if modes != {False, True}:
            raise AssertionError("需要同时验收普通与 free-threaded 两种解释器")
        if len({r["extension_sha256"] for r in record["runs"]}) != 1:
            raise AssertionError("两个解释器未使用同一个扩展二进制")
        record["passed"] = True
    finally:
        args.output.write_text(json.dumps(record, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
