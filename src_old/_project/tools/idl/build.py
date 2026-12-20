"""Build the complete IDL definitions from a Chromium build."""

import argparse
import subprocess
import sys
from pathlib import Path

from tools.idl.extract import DEFAULT_CHROMIUM_VERSION, version_arguments

ROOT = Path(__file__).resolve().parents[2]
WORK = ROOT / "build/idl154"


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.ArgumentDefaultsHelpFormatter
    )
    version_arguments(parser)
    parser.add_argument(
        "--chromium-root",
        type=Path,
        default=ROOT.parents[1] / "chromium/src",
        help="Chromium source tree",
    )
    parser.add_argument(
        "--chromium-out",
        type=Path,
        help="Chromium build directory (defaults to <chromium-root>/out/Idl154Fresh)",
    )
    parser.add_argument("--work-dir", type=Path, help="Intermediate JSON directory")
    parser.add_argument(
        "--output",
        type=Path,
        help="Package path",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Rebuild intermediates and compare without writing the ZIP",
    )
    args = parser.parse_args()
    args.output = args.output or ROOT / "idls" / f"{args.chromium_version}.zip"
    if args.chromium_version != DEFAULT_CHROMIUM_VERSION and not args.chromium_out:
        parser.error("provide --chromium-out for a different Chromium version")
    args.work_dir = args.work_dir or (
        WORK
        if args.chromium_version == DEFAULT_CHROMIUM_VERSION
        else ROOT / "build" / f"idl-{args.chromium_version}"
    )
    out = args.chromium_out or args.chromium_root / "out/Idl154Fresh"
    schema = args.work_dir / "schema-v2.json"
    normalized = args.work_dir / "normalized"
    bindings = out / "gen/third_party/blink/renderer/bindings"
    database = out / "web_idl_database.pickle"
    manifest = out / "source-manifest.json"
    if not database.exists() and not manifest.exists():
        database = bindings / "web_idl_database.pickle"
        manifest = out / "toolchain.ninja"
    if args.output.resolve() in {
        p.resolve() for p in (schema, normalized / "definitions.json", normalized / "audit.json")
    }:
        parser.error("--output conflicts with an intermediate JSON file")
    stages = [
        (
            "extract",
            "--chromium-version",
            args.chromium_version,
            "--v8-version",
            args.v8_version,
            "--chromium-root",
            args.chromium_root,
            "--web-idl-database",
            database,
            "--bindings-dir",
            bindings,
            "--source-manifest",
            manifest,
            "--output",
            schema,
        ),
        ("compile", "--idl", schema, "--bindings-dir", bindings, "--output-dir", normalized),
        ("package", "--input-dir", normalized, "--output", args.output),
    ]
    if args.check:
        stages[-1] += ("--check",)

    # Keep Chromium's Python import path changes local to the extraction process.
    for index, (stage, *options) in enumerate(stages, 1):
        print(f"[{index}/{len(stages)}] {stage}", flush=True)
        result = subprocess.run([sys.executable, "-m", f"tools.idl.{stage}", *options])
        if result.returncode:
            return result.returncode
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
