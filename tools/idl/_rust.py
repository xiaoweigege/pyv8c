"""Run the production archive reader and linker in the same incremental Cargo tree."""

import json
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run(tool: str, archive: Path, *args, data=None):
    package = {"inspect": "pyv8c-idl", "coverage": "pyv8c-bindings"}[tool]
    result = subprocess.check_output(
        [
            "cargo",
            "run",
            "--release",
            "--locked",
            "--offline",
            "--quiet",
            "--target-dir",
            os.environ.get("CARGO_TARGET_DIR", ROOT / "build/runtime/rust"),
            "-p",
            package,
            "--example",
            tool,
            "--",
            archive.resolve(),
            *args,
        ],
        cwd=ROOT,
        input=json.dumps(data, allow_nan=False).encode() if data is not None else None,
    )
    return json.loads(result)
