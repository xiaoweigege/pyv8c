"""Check the standalone Rust dependency graph and V8 binding boundary, offline."""

import argparse
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "src"
REPO = ROOT.parent
# These crates are sufficient for the isolated binding target. Inspect the
# resolved graph, not the set of packages listed in the workspace lockfile.
EDGES = {
    "pyv8c-idl": set(),
    "pyv8c-web-macros": set(),
    "pyv8c-web": {"pyv8c-web-macros"},
    "pyv8c-bindings": {"pyv8c-web", "pyv8c-idl"},
}
HEAVY = {
    "html5ever",
    "scraper",
    "tokio",
    "wreq",
    "reqwest",
    "pyo3",
    "pyo3-ffi",
    "v8",
    "rusty_v8",
    "deno_core",
}


def cargo_graph():
    # Cargo metadata needs platform filtering to work with a Windows-only
    # offline cache. Do not select all features or compile a build script.
    raw = subprocess.check_output(
        [
            "cargo",
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--offline",
            "--filter-platform",
            "x86_64-pc-windows-msvc",
        ],
        cwd=REPO,
        timeout=90,
    )
    meta = json.loads(raw)
    if Path(meta["workspace_root"]).resolve() != REPO:
        raise ValueError("a different Cargo workspace captured this source tree")
    packages = {p["id"]: p for p in meta["packages"]}
    local = {}
    for key, package in packages.items():
        if package["source"] is not None:
            continue
        manifest = Path(package["manifest_path"]).resolve()
        if not manifest.is_relative_to(ROOT / "rust"):
            raise ValueError(f"external private crate: {manifest}")
        local[package["name"]] = key
    graph = {
        node["id"]: [
            dep["pkg"] for dep in node["deps"] if any(k["kind"] != "dev" for k in dep["dep_kinds"])
        ]
        for node in meta["resolve"]["nodes"]
    }
    result = {}
    for name, allowed in EDGES.items():
        key = local[name]
        if any("custom-build" in t["kind"] for t in packages[key]["targets"]):
            raise ValueError(f"{name} must not generate bindings through a build script")
        direct = {packages[dep]["name"] for dep in graph[key] if packages[dep]["source"] is None}
        if direct != allowed:
            raise ValueError(f"{name} depends on {direct}; expected {allowed}")
        seen, pending = set(), [key]
        while pending:
            current = pending.pop()
            if current not in seen:
                seen.add(current)
                pending.extend(graph[current])
        closure = sorted({packages[dep]["name"] for dep in seen})
        blocked = set(closure) & HEAVY
        if blocked:
            raise ValueError(f"{name} pulled in {sorted(blocked)}")
        result[name] = {"direct_local": sorted(direct), "resolved": closure}
    return result


def sources():
    # Focus on concrete cross-tree references, not source length or file names.
    legacy = re.compile(
        r"(?:\.\./)+(?:src|src_old|legacy|crates)/|\bv8_host_support\b|\bBindingOp\b|\bAdapterKind\b"
    )
    # Known Rust-only domains provide concrete canaries, not a proof of
    # ownership. A change introducing new adapter vocabulary still needs review.
    rust_only = re.compile(
        r"\b(?:DOMRect(?:ReadOnly|Init)?|DOMPoint(?:ReadOnly|Init)?|fromRect|fromPoint|"
        r"DataShape|PromiseStub|URLSearchParams|TextDecoder|TextEncoder|BlobPropertyBag|"
        r"FilePropertyBag|ImportNodeOptions|ElementCreationOptions|customElementRegistry|"
        r"XMLHttpRequest|AbortController|AbortSignal|ProgressEvent|Headers|RequestInit|ResponseInit|"
        r"onreadystatechange|encodeInto|ignoreBOM|selfOnly|attributeFilter|attributeOldValue|CustomOptions|EffectSpec)\b"
    )
    count = 0
    for folder in ("abi", "cpp", "rust", "cmake", "pyv8c"):
        for path in (ROOT / folder).rglob("*"):
            if path.suffix not in {".rs", ".cpp", ".h", ".cmake", ".toml", ".py"}:
                continue
            if not path.resolve().is_relative_to(ROOT):
                raise ValueError(f"source path escapes workspace: {path}")
            check_file(path, legacy)
            if folder in {"abi", "cpp"}:
                check_file(path, rust_only)
            count += 1
    check_file(ROOT / "CMakeLists.txt", legacy)
    return count + 1


def check_file(path, pattern):
    for line_no, line in enumerate(path.read_text(encoding="utf-8-sig").splitlines(), 1):
        match = pattern.search(line.replace(chr(92), "/"))
        if match:
            raise ValueError(
                f"{path.relative_to(ROOT)}:{line_no}: disallowed dependency {match[0]}"
            )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    result = {"checked_files": sources(), "standalone": cargo_graph()}
    if args.output:
        args.output.parent.mkdir(exist_ok=True, parents=True)
        args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(f"Checked {result['checked_files']} files and {len(EDGES)} offline crate graphs")


if __name__ == "__main__":
    main()
