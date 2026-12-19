"""Archive normalized definitions without resolving any Realm or environment."""

import argparse
import hashlib
import io
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from tools.idl.schema import validate_sources

VERSION = 3


def canonical(value) -> bytes:
    return json.dumps(
        value, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False
    ).encode()


def load(path: Path) -> tuple[dict, dict]:
    """Read the manifest and normalized definitions without extracting paths to disk."""
    with ZipFile(path) as archive:
        if archive.namelist() not in (
            ["manifest.json", "definitions.json"],
            ["manifest.json", "definitions.json", "exposure.json"],
        ):
            raise ValueError(f"{path}: unexpected IDL archive layout")
        for entry, limit in zip(archive.infolist()[:2], (65536, 64 * 1024 * 1024), strict=True):
            if entry.file_size > limit:
                raise ValueError(f"{path}: oversized {entry.filename}")
        manifest = json.loads(archive.read("manifest.json"))
        data = archive.read("definitions.json")
    if manifest.get("format") != "pyv8c.idl" or manifest.get("version") != VERSION:
        raise ValueError(f"{path}: unsupported IDL archive")
    document = json.loads(data)
    if data != canonical(document) or manifest != metadata(document, data, manifest["sources"]):
        raise ValueError(f"{path}: inconsistent IDL archive")
    return manifest, document


def runtime_package(path, exposure):
    manifest, _ = load(path)
    if (
        exposure["chromium_version"] != manifest["sources"]["chromium_version"]
        or exposure["bindings"]["idl_sha256"] != manifest["idl_sha256"]
    ):
        raise ValueError("exposure does not match definitions")
    result = io.BytesIO()
    with ZipFile(path) as src, ZipFile(result, "w") as dest:
        for name in ("manifest.json", "definitions.json"):
            dest.writestr(src.getinfo(name), src.read(name))
        dest.writestr(
            ZipInfo("exposure.json"),
            json.dumps(exposure, ensure_ascii=False, separators=(",", ":")).encode(),
            compress_type=ZIP_DEFLATED,
        )
    return result.getvalue()


def metadata(document, definitions, sources):
    validate_sources(sources)
    if set(document) != {"interfaces", "definitions", "iterators"} or not document["interfaces"]:
        raise ValueError("expected normalized definitions")
    return {
        "format": "pyv8c.idl",
        "version": VERSION,
        "sources": sources,
        "idl_sha256": hashlib.sha256(definitions).hexdigest(),
        "interfaces": len(document["interfaces"]),
        "definitions": len(document["definitions"]),
        "iterators": len(document["iterators"]),
    }


def build(directory: Path) -> bytes:
    audit = json.loads((directory / "audit.json").read_bytes())
    definitions = (directory / "definitions.json").read_bytes()
    document = json.loads(definitions)
    if (
        definitions != canonical(document)
        or hashlib.sha256(definitions).hexdigest() != audit["definitions_sha256"]
    ):
        raise ValueError("normalized definitions do not match compiler output")
    if len(definitions) > 64 * 1024 * 1024:
        raise ValueError("definitions exceed 64 MiB")
    manifest = canonical(metadata(document, definitions, audit["sources"]))
    if len(manifest) > 65536:
        raise ValueError("manifest exceeds 64 KiB")
    output = io.BytesIO()
    with ZipFile(output, "w", allowZip64=False) as archive:
        archive.writestr(ZipInfo("manifest.json"), manifest)
        archive.writestr(ZipInfo("definitions.json"), definitions, compress_type=ZIP_DEFLATED)
    if output.tell() > 64 * 1024 * 1024:
        raise ValueError("IDL archive exceeds 64 MiB")
    return output.getvalue()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input-dir", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    if args.output.resolve() in [
        (args.input_dir / name).resolve() for name in ("definitions.json", "audit.json")
    ]:
        parser.error("output would overwrite input")
    data = build(args.input_dir)
    if args.check:
        if args.output.read_bytes() != data:
            parser.error("stale IDL package")
    else:
        args.output.parent.mkdir(exist_ok=True, parents=True)
        args.output.write_bytes(data)
    print(args.output, len(data), hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    main()
