"""Compile a Chromium extraction into environment-independent installation candidates."""

import argparse
import hashlib
import json
from collections import Counter
from pathlib import Path

from tools.idl import model, package, schema, specials
from tools.idl.build import ROOT, WORK


def declaration(item):
    result = {
        k: v
        for k, v in item.items()
        if k not in ("id", "source", "constructor_binding", "template_hooks", "binding_evidence")
    }
    for field in ("constructors", "members", "specials", "overloads"):
        if field in result:
            result[field] = [declaration(child) for child in result[field]]
    if item.get("kind") == "enum":
        result["values"] = [entry["name"] for entry in item["values"]]
    return result


def interface_object(item):
    kind = item["kind"]
    if (
        kind == "mixin"
        or kind == "callback_interface"
        and not any(m["kind"] == "constant" for m in item["members"])
    ):
        return dict(shape="none")
    if kind == "namespace":
        return dict(shape="namespace", global_flags=2)
    if kind == "callback_interface":
        return dict(shape="no_prototype", global_flags=2, length=0)
    if "LegacyNoInterfaceObject" in item["extended_attributes"]:
        return dict(shape="prototype_only")
    binding = item["constructor_binding"]
    return dict(
        shape="constructor",
        global_flags=2,
        prototype_flags=7,
        length=binding[0]["length"] if binding else 0,
    )


def property_row(evidence, member=None):
    d = evidence["descriptor"]
    key = evidence["name"]
    if evidence["kind"] == "constant":
        return dict(
            site="interface",
            key=key,
            world="allworlds",
            phase=d["phase"],
            flags=5,
            install="constant",
        )
    access = dict(
        receiver=d["receiver"] == "Check",
        cross_origin=d["cross_origin"] == "Check",
        side_effect=d["side_effect"] == "HasSideEffect",
    )
    row = dict(
        site=d["location"],
        key=key,
        phase=d["phase"],
        world=d["world"],
        flags=d["property_flags"],
        access=access,
    )
    if evidence["kind"] == "attribute":
        access.update(
            setter_cross_origin=d["setter_cross_origin"] == "Check",
            cached_accessor=d["cached_accessor"],
        )
        row.update(
            install="accessor", getter=d["getter"] != "nullptr", setter=d["setter"] is not None
        )
        if member and member["type"]["kind"] == "promise":
            row["promise"] = True
    else:
        row.update(install="method", function_name=key, length=d["length"])
        if (
            member
            and member["overloads"]
            and all(s["return_type"]["kind"] == "promise" for s in member["overloads"])
        ):
            row["promise"] = True
    return row


def check_properties(item):
    owner = item["name"]
    seen = {}
    for row in item["properties"]:
        key = row["key"]
        identity = row["site"], key if isinstance(key, str) else (key["symbol"],)
        for world in (
            ("mainworld", "nonmainworlds") if row["world"] == "allworlds" else (row["world"],)
        ):
            previous = seen.setdefault((*identity, world), row)
            if previous is not row and (
                previous["phase"] == row["phase"] or dict(previous, phase=row["phase"]) != row
            ):
                raise ValueError(f"{owner}: conflicting installation {identity} in {world}")
    for row in item["properties"]:
        if row["install"] == "alias":
            target = seen.get((row["site"], row["alias_of"], "mainworld"))
            if not target or target["install"] != "method" or target["length"] != 0:
                raise ValueError(f"{owner}: missing iterator method {row['alias_of']}")
    for special in item["specials"]:
        asynchronous = special["kind"] == "async_iterable"
        if not asynchronous and not special["default_iterator"]:
            continue
        symbol = "asyncIterator" if asynchronous else "iterator"
        alias = seen.get(("prototype", (symbol,), "mainworld"), {})
        expected = special["default_iterator"] or ("entries" if special["key_type"] else "values")
        if alias.get("alias_of", alias.get("function_name")) != expected:
            raise ValueError(f"{owner}: {symbol} does not match {expected}")


def compile_interface(source, extra, names, parent, trace):
    item = declaration(source)
    owner = source["name"]
    item["object"] = interface_object(source)
    if parent:
        item["object"]["intrinsic_parent"] = parent
    item["handlers"] = list(specials.handlers(source))
    rows = item["properties"] = []
    rows.extend(r for r in extra if r["phase"] == "template")
    evidence = [
        (e, field, index, m)
        for field in ("member", "special")
        for index, m in enumerate(source[field + "s"])
        for e in m.get("binding_evidence", [])
    ]
    evidence.sort(key=lambda t: (t[0]["source"]["file"], t[0]["source"]["line"]))
    locations = {}
    for e, field, index, m in evidence:
        if field == "member" and (m["name"], m["kind"]) != (e["name"], e["kind"]):
            raise ValueError(f"{e['source']}: mismatched member {owner}.{m['name']}")
        row = property_row(e, m if field == "member" else None)
        row[field] = index
        if row["site"] == "prototype" and row["key"] in names:
            row["unscopable"] = True
        identity = (row["site"], row["key"], row["world"], row["phase"])
        start = locations.setdefault(identity, len(rows))
        if start == len(rows):
            rows.append(row)
            if row["install"] == "constant" and item["kind"] == "interface":
                rows.append(dict(row, site="prototype"))
        elif rows[start] != row:
            raise ValueError(f"{e['source']}: conflicting {owner}.{identity}")
        trace.append([owner, start, e["source"]])
    shape = item["object"]["shape"]
    if shape == "constructor":
        rows.append(
            dict(
                site="prototype",
                key="constructor",
                world="allworlds",
                phase="template",
                flags=2,
                install="constructor",
            )
        )
    if shape in ("namespace", "constructor", "prototype_only"):
        rows.append(
            dict(
                site="interface" if shape == "namespace" else "prototype",
                key={"symbol": "toStringTag"},
                world="allworlds",
                phase="template",
                flags=3,
                install="to_string_tag",
            )
        )
    rows.extend(r for r in extra if r["phase"] == "object")
    check_properties(item)
    return item


def compile_document(document, bindings: Path) -> tuple[model.Definitions, dict]:
    schema.validate_document(document)
    report = document["report"]
    if report["unmatched_evidence"]:
        raise ValueError(f"unmatched binding: {report['unmatched_evidence'][0]}")
    extra, unscopables, parents = specials.supplemental(document, bindings)
    owners = {i["name"]: i for i in document["interfaces"]}
    result = model.Definitions(
        interfaces=[], definitions=[declaration(d) for d in document["definitions"]], iterators={}
    )
    trace = []
    for owner, source in owners.items():
        if source["parent"] and source["parent"] not in owners:
            raise ValueError(f"{owner}: missing parent {source['parent']}")
        for mixin in source["includes"]:
            if owners.get(mixin, {}).get("kind") != "mixin":
                raise ValueError(f"{owner}: invalid mixin {mixin}")
        names = {
            m["name"]
            for n in [owner, *source["includes"]]
            for m in owners[n]["members"]
            if "Unscopable" in m["extended_attributes"]
        }
        if source["kind"] != "mixin" and names != unscopables.get(owner, set()):
            raise ValueError(f"{owner}: unscopables mismatch {names} vs {unscopables.get(owner)}")
        item = compile_interface(source, extra[owner], names, parents.get(owner), trace)
        result["interfaces"].append(item)
    for e in report["synthetic_iterator_records"]:
        name = e["interface"]
        prefix, _, owner = name.partition("_")
        if (
            prefix not in ("AsyncIterator", "SyncIterator")
            or owner not in owners
            or e["kind"] != "operation"
        ):
            raise ValueError(f"{e['source']}: invalid synthetic iterator {name}")
        rows = result["iterators"].setdefault(name, [])
        if any(row["key"] == e["name"] and row["world"] == e["world"] for row in rows):
            raise ValueError(f"{e['source']}: duplicate {name}.{e['name']}")
        trace.append([name, len(rows), e["source"]])
        rows.append(property_row(e))
    if len(trace) != report["binding_evidence"]:
        raise ValueError("unaccounted installer evidence")
    required = {
        ("AsyncIterator_" if r["key"]["symbol"] == "asyncIterator" else "SyncIterator_") + i["name"]
        for i in result["interfaces"]
        for r in i["properties"]
        if r["install"] == "alias"
    }
    if required != result["iterators"].keys():
        raise ValueError(f"iterator owner mismatch: {required ^ result['iterators'].keys()}")
    return result, dict(sources=document["sources"], evidence=trace)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--idl", type=Path, default=WORK / "schema-v2.json")
    parser.add_argument(
        "--bindings-dir",
        type=Path,
        default=ROOT.parents[1]
        / "chromium/src/out/Idl154Fresh/gen/third_party/blink/renderer/bindings",
    )
    parser.add_argument("--output-dir", type=Path, default=WORK / "normalized")
    args = parser.parse_args()
    document = json.loads(args.idl.read_bytes())
    result, audit = compile_document(document, args.bindings_dir)
    args.output_dir.mkdir(parents=True, exist_ok=True)
    data = package.canonical(result)
    audit["definitions_sha256"] = hashlib.sha256(data).hexdigest()
    audit["input_sha256"] = hashlib.sha256(package.canonical(document)).hexdigest()
    (args.output_dir / "definitions.json").write_bytes(data)
    (args.output_dir / "audit.json").write_bytes(package.canonical(audit))
    print(
        len(audit["evidence"]),
        "installer records; candidates:",
        Counter(r["install"] for i in result["interfaces"] for r in i["properties"]),
    )


if __name__ == "__main__":
    main()
