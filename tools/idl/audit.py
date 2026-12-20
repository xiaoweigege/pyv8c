"""Audit the linked Window plan; optionally compare it with a raw extraction."""

import argparse
import json
from pathlib import Path

from tools.idl._rust import run
from tools.idl.compile import declaration
from tools.idl.package import load
from tools.idl.schema import validate_document


def check_extraction(path, manifest, compiled):
    snapshot = json.loads(path.read_bytes())
    validate_document(snapshot)
    if snapshot["report"]["unmatched_evidence"]:
        raise ValueError("unmatched generated evidence in IDL")
    if manifest["sources"] != snapshot["sources"]:
        raise ValueError("archive and extraction sources differ")
    if compiled["definitions"] != [declaration(d) for d in snapshot["definitions"]]:
        raise ValueError("archive type definitions differ")
    for item, original in zip(compiled["interfaces"], snapshot["interfaces"], strict=True):
        if any(item[k] != v for k, v in declaration(original).items()):
            raise ValueError(f"archive declaration differs: {original['name']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, type=Path, help="Runtime ZIP with exposure")
    parser.add_argument("--idl", type=Path, help="Optional schema-v2.json to cross-check")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.output.resolve() in (args.archive.resolve(), args.idl and args.idl.resolve()):
        parser.error("output would overwrite an input")
    manifest, compiled = load(args.archive)
    if args.idl:
        check_extraction(args.idl, manifest, compiled)
    result = run("coverage", args.archive)
    result["idl_sha256"] = manifest["idl_sha256"]
    args.output.parent.mkdir(exist_ok=True, parents=True)
    args.output.write_text(
        json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    print(result["chromium_version"], result["interfaces"], "interfaces", result["counts"])


if __name__ == "__main__":
    main()
