"""Versioned, strict schema checks for compiled IDL source snapshots."""

from __future__ import annotations

import re
from collections.abc import Mapping

from tools.idl.evidence import descriptor

FORMAT = "pyv8c-webidl"
SCHEMA_VERSION = 2
_SHA256 = re.compile(r"^[0-9a-f]{64}$")
_KINDS = {"interface", "mixin", "namespace", "callback_interface"}
_MEMBER_KINDS = {"operation", "attribute", "constant"}
_TYPE_KINDS = {
    "named",
    "nullable",
    "union",
    "sequence",
    "frozen_array",
    "observable_array",
    "record",
    "promise",
    "variadic",
    "typedef",
}


class SchemaError(ValueError):
    """A schema violation with a path suitable for extraction diagnostics."""


def _fail(path: str, message: str) -> None:
    raise SchemaError(f"{path}: {message}")


def _mapping(
    value: object, path: str, required: set[str], optional: set[str] = frozenset()
) -> Mapping:
    if not isinstance(value, Mapping):
        _fail(path, "expected object")
    missing = required - value.keys()
    unknown = value.keys() - required - optional
    if missing:
        _fail(path, f"missing fields: {', '.join(sorted(missing))}")
    if unknown:
        _fail(path, f"unknown fields: {', '.join(sorted(unknown))}")
    return value


def _string(value: object, path: str, *, nonempty: bool = True) -> str:
    if not isinstance(value, str) or (nonempty and not value):
        _fail(path, "expected non-empty string" if nonempty else "expected string")
    if "\0" in value:
        _fail(path, "NUL is not allowed")
    return value


def _strings(value: object, path: str) -> list[str]:
    if not isinstance(value, list):
        _fail(path, "expected string array")
    return [_string(item, f"{path}[{index}]") for index, item in enumerate(value)]


def _type(value: object, path: str, depth: int = 0) -> None:
    if depth > 64:
        _fail(path, "type nesting exceeds 64")
    if not isinstance(value, Mapping):
        _fail(path, "expected type object")
    kind = value.get("kind")
    if kind not in _TYPE_KINDS:
        _fail(f"{path}.kind", f"unknown type kind {kind!r}")
    if kind == "named":
        _mapping(value, path, {"kind", "name"}, {"annotations"})
        _string(value["name"], f"{path}.name")
    elif kind in {
        "nullable",
        "sequence",
        "frozen_array",
        "observable_array",
        "promise",
        "variadic",
        "typedef",
    }:
        extra = {"name"} if kind == "typedef" else set()
        _mapping(value, path, {"kind", "inner", *extra}, {"annotations"})
        if kind == "typedef":
            _string(value["name"], f"{path}.name")
        _type(value["inner"], f"{path}.inner", depth + 1)
    elif kind == "union":
        _mapping(value, path, {"kind", "members"}, {"annotations"})
        members = value["members"]
        if not isinstance(members, list) or len(members) < 2:
            _fail(f"{path}.members", "union requires at least two member types")
        for index, member in enumerate(members):
            _type(member, f"{path}.members[{index}]", depth + 1)
    elif kind == "record":
        _mapping(value, path, {"kind", "key", "value"}, {"annotations"})
        _type(value["key"], f"{path}.key", depth + 1)
        _type(value["value"], f"{path}.value", depth + 1)
    if "annotations" in value:
        _strings(value["annotations"], f"{path}.annotations")


def _argument(value: object, path: str) -> None:
    _mapping(value, path, {"name", "type", "optionality", "default", "extended_attributes"})
    _string(value["name"], f"{path}.name")
    if value["optionality"] not in {"required", "optional", "variadic"}:
        _fail(f"{path}.optionality", "expected required, optional, or variadic")
    if value["optionality"] == "variadic" and value["default"] is not None:
        _fail(path, "variadic argument cannot have a default")
    if value["default"] is not None:
        _string(value["default"], f"{path}.default", nonempty=False)
    _type(value["type"], f"{path}.type")
    _strings(value["extended_attributes"], f"{path}.extended_attributes")


def _member(value: object, path: str) -> None:
    if not isinstance(value, Mapping):
        _fail(path, "expected object")
    kind = value.get("kind")
    if kind not in _MEMBER_KINDS:
        _fail(f"{path}.kind", f"unknown member kind {kind!r}")
    common = {"kind", "name", "static", "declared_in", "exposure", "extended_attributes", "source"}
    if kind == "operation":
        _mapping(value, path, common | {"overloads", "special"}, {"binding_evidence"})
        overloads = value["overloads"]
        if not isinstance(overloads, list) or not overloads:
            _fail(f"{path}.overloads", "operation requires at least one overload")
        for overload_index, overload in enumerate(overloads):
            overload_path = f"{path}.overloads[{overload_index}]"
            _mapping(
                overload,
                overload_path,
                {
                    "arguments",
                    "required_arguments",
                    "return_type",
                    "exposure",
                    "extended_attributes",
                    "source",
                },
            )
            if not isinstance(overload["arguments"], list):
                _fail(f"{overload_path}.arguments", "expected array")
            for index, argument in enumerate(overload["arguments"]):
                _argument(argument, f"{overload_path}.arguments[{index}]")
            required = overload["required_arguments"]
            if type(required) is not int or required < 0 or required > len(overload["arguments"]):
                _fail(f"{overload_path}.required_arguments", "out of range")
            _type(overload["return_type"], f"{overload_path}.return_type")
            _strings(overload["exposure"], f"{overload_path}.exposure")
            _strings(overload["extended_attributes"], f"{overload_path}.extended_attributes")
            _mapping(overload["source"], f"{overload_path}.source", {"files", "line"})
            _strings(overload["source"]["files"], f"{overload_path}.source.files")
            if type(overload["source"]["line"]) is not int or overload["source"]["line"] < 1:
                _fail(f"{overload_path}.source.line", "expected positive integer")
        _string(value["special"], f"{path}.special", nonempty=False)
    elif kind == "attribute":
        _mapping(value, path, common | {"type", "readonly", "stringifier"}, {"binding_evidence"})
        _type(value["type"], f"{path}.type")
        if type(value["readonly"]) is not bool or type(value["stringifier"]) is not bool:
            _fail(path, "readonly and stringifier must be booleans")
    else:
        _mapping(value, path, common | {"type", "value"}, {"binding_evidence"})
        _type(value["type"], f"{path}.type")
        _string(value["value"], f"{path}.value", nonempty=False)
    name_empty = kind == "operation" and bool(value.get("special"))
    _string(value["name"], f"{path}.name", nonempty=not name_empty)
    _string(value["declared_in"], f"{path}.declared_in")
    if type(value["static"]) is not bool:
        _fail(f"{path}.static", "expected boolean")
    _strings(value["exposure"], f"{path}.exposure")
    _strings(value["extended_attributes"], f"{path}.extended_attributes")
    if "binding_evidence" in value:
        _binding_evidence(value["binding_evidence"], f"{path}.binding_evidence")
    _mapping(value["source"], f"{path}.source", {"files", "line"})
    _strings(value["source"]["files"], f"{path}.source.files")
    line = value["source"]["line"]
    if type(line) is not int or line < 1:
        _fail(f"{path}.source.line", "expected positive integer")


def _evidence_item(item: object, path: str, *, include_interface: bool = False) -> None:
    required = {"location", "world", "installer", "source", "fields", "name", "kind", "descriptor"}
    if include_interface:
        required.add("interface")
    _mapping(item, path, required)
    if include_interface:
        _string(item["interface"], f"{path}.interface")
    _string(item["name"], f"{path}.name")
    if item["kind"] not in _MEMBER_KINDS:
        _fail(f"{path}.kind", f"unknown generated member kind {item['kind']!r}")
    for field in ("location", "world", "installer"):
        _string(item[field], f"{path}.{field}")
    _mapping(item["source"], f"{path}.source", {"file", "line"})
    _string(item["source"]["file"], f"{path}.source.file")
    if type(item["source"]["line"]) is not int or item["source"]["line"] < 1:
        _fail(f"{path}.source.line", "expected positive integer")
    _strings(item["fields"], f"{path}.fields")
    try:
        expected = descriptor(item["kind"], item["fields"], item["installer"])
    except (KeyError, ValueError, IndexError) as error:
        _fail(path, f"invalid generated descriptor: {error}")
    if (item["location"], item["world"]) != (
        expected.get("location", "constant_table"),
        expected.get("world", "all"),
    ):
        _fail(path, "location/world conflicts with generated fields")
    if item["descriptor"] != expected:
        _fail(path, "descriptor conflicts with generated fields")


def _binding_evidence(evidence: object, path: str) -> None:
    if not isinstance(evidence, list):
        _fail(path, "expected array")
    for index, item in enumerate(evidence):
        _evidence_item(item, f"{path}[{index}]")


def _definition(value: object, path: str) -> None:
    if not isinstance(value, Mapping):
        _fail(path, "expected object")
    kind = value.get("kind")
    common = {"id", "name", "kind", "source", "extended_attributes"}
    if kind == "enum":
        _mapping(value, path, common | {"values"})
        if not isinstance(value["values"], list) or not value["values"]:
            _fail(f"{path}.values", "enum requires values")
        seen = set()
        for index, item in enumerate(value["values"]):
            item_path = f"{path}.values[{index}]"
            _mapping(item, item_path, {"name"}, {"binding_evidence"})
            name = _string(item["name"], f"{item_path}.name", nonempty=False)
            if name in seen:
                _fail(item_path, "duplicate enum value")
            seen.add(name)
            if "binding_evidence" in item:
                _binding_evidence(item["binding_evidence"], f"{item_path}.binding_evidence")
    elif kind == "dictionary":
        _mapping(value, path, common | {"parent", "members"})
        if value["parent"] is not None:
            _string(value["parent"], f"{path}.parent")
        if not isinstance(value["members"], list):
            _fail(f"{path}.members", "expected array")
        names = set()
        for index, item in enumerate(value["members"]):
            item_path = f"{path}.members[{index}]"
            _mapping(
                item,
                item_path,
                {"name", "type", "required", "default", "extended_attributes", "source"},
            )
            name = _string(item["name"], f"{item_path}.name")
            if name in names:
                _fail(item_path, "duplicate dictionary member")
            names.add(name)
            _type(item["type"], f"{item_path}.type")
            if type(item["required"]) is not bool:
                _fail(f"{item_path}.required", "expected boolean")
            if item["default"] is not None:
                _string(item["default"], f"{item_path}.default", nonempty=False)
            _strings(item["extended_attributes"], f"{item_path}.extended_attributes")
            _mapping(item["source"], f"{item_path}.source", {"files", "line"})
            _strings(item["source"]["files"], f"{item_path}.source.files")
            if type(item["source"]["line"]) is not int or item["source"]["line"] < 1:
                _fail(f"{item_path}.source.line", "expected positive integer")
    elif kind == "typedef":
        _mapping(value, path, common | {"type"})
        _type(value["type"], f"{path}.type")
    elif kind == "callback_function":
        _mapping(value, path, common | {"signatures"})
        if not isinstance(value["signatures"], list) or not value["signatures"]:
            _fail(f"{path}.signatures", "callback requires a signature")
        for index, signature in enumerate(value["signatures"]):
            signature_path = f"{path}.signatures[{index}]"
            _mapping(signature, signature_path, {"arguments", "required_arguments", "return_type"})
            if not isinstance(signature["arguments"], list):
                _fail(f"{signature_path}.arguments", "expected array")
            for argument_index, argument in enumerate(signature["arguments"]):
                _argument(argument, f"{signature_path}.arguments[{argument_index}]")
            required = signature["required_arguments"]
            if type(required) is not int or required < 0 or required > len(signature["arguments"]):
                _fail(f"{signature_path}.required_arguments", "out of range")
            _type(signature["return_type"], f"{signature_path}.return_type")
    elif kind == "observable_array":
        _mapping(value, path, common | {"element_type"})
        _type(value["element_type"], f"{path}.element_type")
    else:
        _fail(f"{path}.kind", f"unknown definition kind {kind!r}")
    _string(value["id"], f"{path}.id")
    _string(value["name"], f"{path}.name")
    _strings(value["extended_attributes"], f"{path}.extended_attributes")
    _mapping(value["source"], f"{path}.source", {"files", "line"})
    _strings(value["source"]["files"], f"{path}.source.files")
    if type(value["source"]["line"]) is not int or value["source"]["line"] < 1:
        _fail(f"{path}.source.line", "expected positive integer")


def validate_sources(value: object) -> None:
    sources = _mapping(
        value,
        "$.sources",
        {
            "chromium_version",
            "v8_version",
            "web_idl_database_sha256",
            "bindings_manifest_sha256",
            "source_manifest_sha256",
            "extractor_version",
        },
    )
    for field in ("chromium_version", "v8_version", "extractor_version"):
        _string(sources[field], f"$.sources.{field}")
    for field in (
        "web_idl_database_sha256",
        "bindings_manifest_sha256",
        "source_manifest_sha256",
    ):
        if field in sources and (
            not isinstance(sources[field], str) or not _SHA256.fullmatch(sources[field])
        ):
            _fail(f"$.sources.{field}", "expected lowercase SHA-256")


def validate_document(document: object) -> None:
    """Validate schema v2 and reject legacy IDL archives without migration."""
    _mapping(
        document,
        "$",
        {"format", "schema_version", "sources", "interfaces", "definitions", "report"},
    )
    if document["format"] != FORMAT:
        _fail("$.format", f"expected {FORMAT!r}; legacy IDL documents are unsupported")
    if type(document["schema_version"]) is not int or document["schema_version"] != SCHEMA_VERSION:
        _fail("$.schema_version", f"unsupported schema; expected {SCHEMA_VERSION}")
    validate_sources(document["sources"])
    interfaces = document["interfaces"]
    if not isinstance(interfaces, list):
        _fail("$.interfaces", "expected array")
    names: set[str] = set()
    ids: set[str] = set()
    for index, interface in enumerate(interfaces):
        path = f"$.interfaces[{index}]"
        _mapping(
            interface,
            path,
            {
                "id",
                "name",
                "kind",
                "parent",
                "includes",
                "exposure",
                "extended_attributes",
                "members",
                "constructors",
                "constructor_binding",
                "specials",
                "source",
            },
            {"template_hooks"},
        )
        hooks = interface.get("template_hooks", [])
        if not isinstance(hooks, list):
            _fail(path, "template_hooks must be an array")
        for hook_index, hook in enumerate(hooks):
            hook_path = f"{path}.template_hooks[{hook_index}]"
            _mapping(
                hook, hook_path, {"target", "call", "source"}, {"access_check", "named", "indexed"}
            )
            _string(hook["target"], f"{hook_path}.target")
            _mapping(hook["source"], f"{hook_path}.source", {"file", "line"})
            _string(hook["source"]["file"], f"{hook_path}.source.file")
            if type(hook["source"]["line"]) is not int or hook["source"]["line"] < 1:
                _fail(f"{hook_path}.source.line", "expected positive integer")
            if hook["call"] not in {
                "SetHandler",
                "SetAccessCheckCallbackAndHandler",
                "SetImmutableProto",
                "MarkAsUndetectable",
            }:
                _fail(f"{hook_path}.call", "unknown template hook")
            if hook["call"] == "SetAccessCheckCallbackAndHandler":
                _string(hook.get("access_check"), f"{hook_path}.access_check")
            elif "access_check" in hook:
                _fail(
                    f"{hook_path}.access_check", "only valid for SetAccessCheckCallbackAndHandler"
                )
            if "Handler" in hook["call"] and not ({"named", "indexed"} & hook.keys()):
                _fail(hook_path, "missing property handlers")
            for kind in ("named", "indexed"):
                if kind in hook:
                    keys = {
                        "getter",
                        "setter",
                        "query",
                        "deleter",
                        "enumerator",
                        "definer",
                        "descriptor",
                        "data",
                        "flags",
                    }
                    if kind == "indexed":
                        keys.update({"index_of", "iterable_to_list"})
                    values = _mapping(hook[kind], f"{hook_path}.{kind}", keys)
                    for field, token in values.items():
                        _string(token, f"{hook_path}.{kind}.{field}")
        identifier = _string(interface["id"], f"{path}.id")
        name = _string(interface["name"], f"{path}.name")
        if identifier in ids or name in names:
            _fail(path, "duplicate interface id or name")
        ids.add(identifier)
        names.add(name)
        if interface["kind"] not in _KINDS:
            _fail(f"{path}.kind", f"unknown interface kind {interface['kind']!r}")
        if interface["parent"] is not None:
            _string(interface["parent"], f"{path}.parent")
        _strings(interface["includes"], f"{path}.includes")
        _strings(interface["exposure"], f"{path}.exposure")
        _strings(interface["extended_attributes"], f"{path}.extended_attributes")
        specials = interface["specials"]
        if not isinstance(specials, list):
            _fail(f"{path}.specials", "expected array")
        for special_index, special in enumerate(specials):
            special_path = f"{path}.specials[{special_index}]"
            _mapping(
                special,
                special_path,
                {
                    "kind",
                    "key_type",
                    "value_type",
                    "default_iterator",
                    "extended_attributes",
                    "source",
                },
                {"binding_evidence"},
            )
            if special["kind"] not in {
                "iterable",
                "async_iterable",
                "maplike",
                "setlike",
                "indexed_named_properties",
                "stringifier",
            }:
                _fail(f"{special_path}.kind", f"unknown special kind {special['kind']!r}")
            for type_field in ("key_type", "value_type"):
                if special[type_field] is not None:
                    _type(special[type_field], f"{special_path}.{type_field}")
            iterator = special["default_iterator"]
            expected_iterator = {
                "iterable": {"entries" if special["key_type"] is not None else "values"},
                "maplike": {"entries"},
                "setlike": {"values"},
                "async_iterable": {None},
            }.get(special["kind"], {None})
            if iterator not in expected_iterator:
                _fail(f"{special_path}.default_iterator", "invalid default iterator for special")
            _strings(special["extended_attributes"], f"{special_path}.extended_attributes")
            _mapping(special["source"], f"{special_path}.source", {"files", "line"})
            _strings(special["source"]["files"], f"{special_path}.source.files")
            if type(special["source"]["line"]) is not int or special["source"]["line"] < 1:
                _fail(f"{special_path}.source.line", "expected positive integer")
            if "binding_evidence" in special:
                _binding_evidence(special["binding_evidence"], f"{special_path}.binding_evidence")
        constructors = interface["constructors"]
        if not isinstance(constructors, list):
            _fail(f"{path}.constructors", "expected array")
        for constructor_index, constructor in enumerate(constructors):
            constructor_path = f"{path}.constructors[{constructor_index}]"
            _mapping(
                constructor,
                constructor_path,
                {"arguments", "required_arguments", "extended_attributes", "exposure", "source"},
            )
            if not isinstance(constructor["arguments"], list):
                _fail(f"{constructor_path}.arguments", "expected array")
            for arg_index, argument in enumerate(constructor["arguments"]):
                _argument(argument, f"{constructor_path}.arguments[{arg_index}]")
            required = constructor["required_arguments"]
            if (
                type(required) is not int
                or required < 0
                or required > len(constructor["arguments"])
            ):
                _fail(f"{constructor_path}.required_arguments", "out of range")
            _strings(constructor["extended_attributes"], f"{constructor_path}.extended_attributes")
            _strings(constructor["exposure"], f"{constructor_path}.exposure")
            _mapping(constructor["source"], f"{constructor_path}.source", {"files", "line"})
            _strings(constructor["source"]["files"], f"{constructor_path}.source.files")
            if type(constructor["source"]["line"]) is not int or constructor["source"]["line"] < 1:
                _fail(f"{constructor_path}.source.line", "expected positive integer")
        constructor_binding = interface["constructor_binding"]
        if not isinstance(constructor_binding, list) or len(constructor_binding) > 1:
            _fail(
                f"{path}.constructor_binding", "expected zero or one generated constructor record"
            )
        for index, item in enumerate(constructor_binding):
            item_path = f"{path}.constructor_binding[{index}]"
            _mapping(item, item_path, {"handler", "length", "source"})
            _string(item["handler"], f"{item_path}.handler")
            if type(item["length"]) is not int or item["length"] < 0:
                _fail(f"{item_path}.length", "expected non-negative integer")
            _mapping(item["source"], f"{item_path}.source", {"file", "line"})
            _string(item["source"]["file"], f"{item_path}.source.file")
            if type(item["source"]["line"]) is not int or item["source"]["line"] < 1:
                _fail(f"{item_path}.source.line", "expected positive integer")
        if constructor_binding and not constructors:
            _fail(
                f"{path}.constructor_binding",
                "generated constructor exists without an IDL constructor",
            )
        if constructors and not constructor_binding:
            _fail(
                f"{path}.constructor_binding",
                "IDL constructor has no generated constructor evidence",
            )
        if constructor_binding:
            expected_length = min(item["required_arguments"] for item in constructors)
            if constructor_binding[0]["handler"] != "ConstructorCallback":
                _fail(
                    f"{path}.constructor_binding[0].handler",
                    "unsupported generated constructor handler",
                )
            if constructor_binding[0]["length"] != expected_length:
                _fail(
                    f"{path}.constructor_binding[0].length",
                    f"conflicts with IDL overload length {expected_length}",
                )
        _mapping(interface["source"], f"{path}.source", {"files", "line"})
        _strings(interface["source"]["files"], f"{path}.source.files")
        line = interface["source"]["line"]
        if type(line) is not int or line < 1:
            _fail(f"{path}.source.line", "expected positive integer")
        members = interface["members"]
        if not isinstance(members, list):
            _fail(f"{path}.members", "expected array")
        member_keys: set[tuple[str, str, bool, str]] = set()
        for member_index, member in enumerate(members):
            member_path = f"{path}.members[{member_index}]"
            _member(member, member_path)
            key = (member["kind"], member["name"], member["static"], member.get("special", ""))
            if key in member_keys:
                _fail(member_path, "duplicate member; represent operation overloads in one entry")
            member_keys.add(key)
    definitions = document["definitions"]
    if not isinstance(definitions, list):
        _fail("$.definitions", "expected array")
    definition_names = set(names)
    definition_ids = set(ids)
    for index, definition in enumerate(definitions):
        path = f"$.definitions[{index}]"
        _definition(definition, path)
        if definition["name"] in definition_names or definition["id"] in definition_ids:
            _fail(path, "duplicate definition name or id")
        definition_names.add(definition["name"])
        definition_ids.add(definition["id"])
    report = _mapping(
        document["report"],
        "$.report",
        {
            "binding_evidence",
            "matched_evidence",
            "synthetic_iterator_evidence",
            "synthetic_iterator_records",
            "unmatched_evidence",
            "generated_files",
            "installer_tables",
        },
    )
    for field in (
        "generated_files",
        "installer_tables",
        "binding_evidence",
        "matched_evidence",
        "synthetic_iterator_evidence",
    ):
        if type(report[field]) is not int or report[field] < 0:
            _fail(f"$.report.{field}", "expected non-negative integer")
    synthetic_records = report["synthetic_iterator_records"]
    if not isinstance(synthetic_records, list):
        _fail("$.report.synthetic_iterator_records", "expected array")
    for index, item in enumerate(synthetic_records):
        _evidence_item(
            item, f"$.report.synthetic_iterator_records[{index}]", include_interface=True
        )
    if len(synthetic_records) != report["synthetic_iterator_evidence"]:
        _fail(
            "$.report.synthetic_iterator_records",
            "record count conflicts with synthetic_iterator_evidence",
        )
    unmatched = report["unmatched_evidence"]
    if not isinstance(unmatched, list):
        _fail("$.report.unmatched_evidence", "expected array")
    for index, item in enumerate(unmatched):
        _evidence_item(item, f"$.report.unmatched_evidence[{index}]", include_interface=True)
    if (
        report["matched_evidence"] + len(synthetic_records) + len(unmatched)
        != report["binding_evidence"]
    ):
        _fail(
            "$.report",
            "matched, synthetic, and unmatched evidence counts do not sum to binding_evidence",
        )
