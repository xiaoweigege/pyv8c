"""Validate framework implementation declarations against the full IDL."""

from __future__ import annotations

import hashlib
import json
import subprocess
from pathlib import Path
from typing import Any

from tools.idl.schema import validate_document


def native_registry():
    """Use the same Cargo output as the linker and CMake, not a local manifest."""
    return json.loads(
        subprocess.check_output(
            ["cargo", "run", "--locked", "--quiet", "-p", "pyv8c-idl", "--example", "bindings"],
            cwd=Path(__file__).resolve().parents[2],
        )
    )


class PlanError(ValueError):
    """Invalid env, implementation manifest, or plan consistency error."""


def _canonical_digest(value: object) -> str:
    data = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode(
        "utf-8"
    )
    return hashlib.sha256(data).hexdigest()


def _load_json(path: Path) -> dict[str, Any]:
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise PlanError(f"{path}: cannot read JSON: {error}") from error
    if not isinstance(value, dict):
        raise PlanError(f"{path}: top-level JSON value must be an object")
    return value


def validate_registry(idl, registry):
    """Check the shared registry without choosing a Realm or enabling features."""
    validate_document(idl)
    if idl["report"]["unmatched_evidence"]:
        raise PlanError("unmatched generated evidence in IDL")
    interfaces_by_name = {item["name"]: item for item in idl["interfaces"]}
    for interface in idl["interfaces"]:
        parent = interface["parent"]
        if parent is not None and parent not in interfaces_by_name:
            raise PlanError(f"{interface['name']}: unknown parent interface {parent!r}")
        for mixin in interface["includes"]:
            target = interfaces_by_name.get(mixin)
            if target is None or target["kind"] != "mixin":
                raise PlanError(
                    f"{interface['name']}: includes target {mixin!r} is not a declared mixin"
                )
    for interface in idl["interfaces"]:
        chain: set[str] = set()
        current = interface
        while current["parent"] is not None:
            if current["name"] in chain:
                raise PlanError(f"inheritance cycle includes {current['name']}")
            chain.add(current["name"])
            current = interfaces_by_name[current["parent"]]
    operations = {}
    for row in registry["members"]:
        owner, key = row["interface"], row["member"]
        for field in ("operation", "getter", "setter"):
            if row.get(field) and row[field] not in registry["operations"]:
                raise PlanError(f"{owner}.{key}: {row[field]} not registered")
        if row.get("reference") and row["reference"] not in interfaces_by_name:
            raise PlanError(f"{owner}.{key}: unknown reference")
        kind = "operation" if "operation" in row else "attribute"
        candidates = [
            e
            for member in interfaces_by_name.get(owner, {}).get("members", [])
            if member["name"] == key and member["kind"] == kind and not member["static"]
            for e in member.get("binding_evidence", [])
            if e["location"] == row["site"] and e["descriptor"]["world"] != "nonmainworlds"
        ]
        if not candidates or any(
            (kind == "operation" and e["descriptor"]["length"] != row["length"])
            or (row.get("setter") and not e["descriptor"]["setter"])
            for e in candidates
        ):
            raise PlanError(f"{owner}.{key}: missing or incompatible {kind}")
        if kind == "operation":
            operations[owner, key, False] = row["operation"]
    return interfaces_by_name, operations
