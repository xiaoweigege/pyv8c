"""Static Rust registry and DOM ABI checks."""

import argparse
import json
import re
import zipfile
from collections import Counter
from pathlib import Path

from tools.idl.package import load
from tools.idl.registry import (
    PlanError,
    _canonical_digest,
    _load_json,
    native_registry,
    validate_registry,
)

ROOT = Path(__file__).resolve().parents[2]


def check_bridge():
    web = ROOT / "src/cpp/web"
    sources = "\n".join(p.read_text(encoding="utf-8") for p in web.rglob("*.cpp"))
    rust = (ROOT / "src/rust/core/src/dom/command.rs").read_text(encoding="utf-8")

    def opcode_table(text):
        body = (
            text.split("command_tags!(DomOperation:", 1)[-1]
            if "command_tags!" in text
            else text.split("enum class DomOperation", 1)[-1]
        )
        return dict(re.findall(r"(\w+)\s*=\s*(\d+)", body.split("}", 1)[0]))

    abi = opcode_table((ROOT / "src/abi/dom_abi.h").read_text(encoding="utf-8"))
    if not abi or abi != opcode_table(rust) or len(set(abi.values())) != len(abi):
        raise PlanError("C++ and Rust DOM operation IDs differ or are ambiguous")
    cpp_ops = set(re.findall(r"DomOperation::(\w+)", sources))
    rust_ops = set(re.findall(r"DomOperation::(\w+)\s*=>", rust))
    missing = (cpp_ops | set(abi)) - rust_ops | (cpp_ops - set(abi))
    if missing:
        raise PlanError(f"Rust DOM operations missing: {sorted(missing)}")
    if "fn pyv8c_runtime_abi_version()" not in (
        ROOT / "src/rust/core/src/abi/runtime.rs"
    ).read_text(encoding="utf-8"):
        raise PlanError("missing runtime.abi_version implementation")
    return {name: int(abi[name]) for name in sorted(cpp_ops)}


def audit(idl, inventory):
    interfaces, registered = validate_registry(idl, inventory)
    bridge = check_bridge()
    differences = []
    for key, setter in inventory["globals"]:
        if not any(
            m["name"] == key
            and m["kind"] == "attribute"
            and any(
                row["location"] == "instance" and bool(row["descriptor"]["setter"]) == setter
                for row in m.get("binding_evidence", [])
            )
            for m in interfaces["Window"]["members"]
        ):
            raise PlanError(f"missing or incompatible global accessor Window.{key}")
    for owner, op in inventory["constructors"].items():
        if op == "IllegalConstructor" and interfaces[owner]["constructor_binding"]:
            differences.append(f"{owner}: HTML constructor not implemented")
        if op == "Unsupported":
            differences.append(f"{owner}: unsupported constructor")
    callbacks = set(inventory["constructors"].values())
    for row in inventory["members"]:
        callbacks.update(row[k] for k in ("operation", "getter", "setter") if row.get(k))
        if "getter" in row and not row["setter"]:
            owner, key = row["interface"], row["member"]
            member = next(
                m
                for m in interfaces[owner]["members"]
                if m["name"] == key and m["kind"] == "attribute"
            )
            if any(e["descriptor"]["setter"] for e in member["binding_evidence"]):
                differences.append(f"{owner}.{key}: unsupported setter")
    # Generated operations need no literal BindingOp branch in C++.
    adapters = dict(inventory["adapters"])
    missing = {
        name
        for name in callbacks - set(inventory["constructors"].values())
        if inventory["operations"][name] not in adapters
    }
    if missing:
        raise PlanError(f"missing dispatch: {sorted(missing)}")
    counts = Counter()
    unresolved = []
    members = []
    declarations = []
    attached = 0
    for name, interface in sorted(interfaces.items()):
        if interface["kind"] == "mixin":
            counts["mixins"] += 1
            continue
        if interface["constructor_binding"]:
            counts["constructor_groups"] += 1
        for member in interface["members"]:
            key = f"{name}.{member['name']}"
            rows = member.get("binding_evidence", [])
            attached += len(rows)
            entry = {
                "member": key,
                "kind": member["kind"],
                "static": member["static"],
                "phases": sorted({r["descriptor"]["phase"] for r in rows}),
            }
            declarations.append(entry)
            if not rows:
                special = member.get("special")
                if interface["kind"] == "callback_interface" and member["kind"] == "operation":
                    entry["via"] = "callback"
                    counts["callback_operations"] += 1
                elif special == "stringifier" and any(
                    s["kind"] == special and s.get("binding_evidence")
                    for s in interface["specials"]
                ):
                    entry["via"] = "stringifier"
                    counts["stringifiers"] += 1
                elif special in ("getter", "setter", "deleter"):
                    key_type = member["overloads"][0]["arguments"][0]["type"].get("name")
                    handler = {"unsigned long": "indexed", "DOMString": "named"}.get(key_type)
                    entry.update(via=handler, special=special)
                    if handler and any(
                        h["call"] == "SetHandler"
                        and h.get(handler, {}).get(special, "nullptr") != "nullptr"
                        for h in interface.get("template_hooks", [])
                    ):
                        counts["interceptors"] += 1
                    else:
                        unresolved.append(dict(entry, source=member["source"]))
                else:
                    unresolved.append(
                        {"member": key, "special": special, "source": member["source"]}
                    )
                continue
            if any((r["name"], r["kind"]) != (member["name"], member["kind"]) for r in rows):
                raise PlanError(f"{key}: mismatched installation evidence")
            counts[member["kind"]] += 1
            if member["kind"] == "operation":
                operation = registered.get((name, member["name"], member["static"]))
                source = "registry" if operation else "unsupported_policy"
                members.append(
                    {
                        "member": key,
                        "static": member["static"],
                        "source": source,
                        "route": "rust" if operation else "unsupported",
                        "route_id": operation,
                    }
                )
        counts["special_rows"] += sum(
            len(s.get("binding_evidence", [])) for s in interface["specials"]
        )
    attached += counts["special_rows"] + sum(
        len(v.get("binding_evidence", []))
        for definition in idl["definitions"]
        for v in definition.get("values", [])
    )
    if attached != idl["report"]["matched_evidence"]:
        raise PlanError(
            f"expected {idl['report']['matched_evidence']} matched records, found {attached}"
        )
    counts.update(attached=attached, dom_operations=len(bridge), differences=len(differences))
    counts.update(registered=len(registered), unresolved=len(unresolved))
    return {
        "format": "pyv8c-static-audit",
        "sources": idl["sources"],
        "idl_sha256": _canonical_digest(idl),
        "counts": dict(counts),
        "differences": differences,
        "unresolved": unresolved,
        "dom_operations": bridge,
        "inventory": inventory,
        "unassigned_operations": sorted(set(inventory["operations"]) - callbacks),
        "operations": members,
        "declarations": declarations,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--idl", required=True, type=Path)
    parser.add_argument(
        "--archive", type=Path, help="Verify packaged declarations against the extraction"
    )
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    snapshot = _load_json(args.idl)
    registry = native_registry()
    result = audit(snapshot, registry)
    if args.archive:
        from tools.idl.compile import declaration

        manifest, compiled = load(args.archive)
        if manifest["sources"] != snapshot["sources"]:
            raise PlanError("archive and extraction sources differ")
        if compiled["definitions"] != [declaration(d) for d in snapshot["definitions"]]:
            raise PlanError("archive type definitions differ")
        for item, original in zip(compiled["interfaces"], snapshot["interfaces"], strict=True):
            if any(item[k] != v for k, v in declaration(original).items()):
                raise PlanError(f"archive declaration differs: {original['name']}")
        result["archive_idl_sha256"] = manifest["idl_sha256"]
        with zipfile.ZipFile(args.archive) as archive:
            env = (
                json.loads(archive.read("exposure.json"))
                if "exposure.json" in archive.namelist()
                else None
            )
        if env is not None:
            if (
                env["chromium_version"] != manifest["sources"]["chromium_version"]
                or env["bindings"]["idl_sha256"] != manifest["idl_sha256"]
            ):
                raise PlanError("exposure and archive differ")
            window = next(r for r in env["bindings"]["realms"] if r["name"] == "Window")[
                "interfaces"
            ]
            unused = []
            for row in registry["members"]:
                owner, key = row["interface"], row["member"]
                names = window.get(owner, {}).get(row["site"], [])
                if not any(
                    (entry if isinstance(entry, str) else entry[0]) == key for entry in names
                ):
                    unused.append(f"{owner}.{key}")
            unused.extend(
                f"{owner}.constructor" for owner in registry["constructors"] if owner not in window
            )
            result["unused_window_bindings"] = sorted(unused)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(result["counts"], result["differences"])
    return int(bool(result["unresolved"]))


if __name__ == "__main__":
    raise SystemExit(main())
