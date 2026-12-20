"""Chromium IDLMemberInstaller table layouts and template hooks."""

from __future__ import annotations

import re

_TABLE = re.compile(
    r"static\s+const\s+IDLMemberInstaller::(?P<category>Attribute|Operation|ConstantValue|NoAllocDirectCall(?:Attribute|Operation))Config\s+"
    r"(?P<table>k[A-Za-z0-9_]+Table)\s*\[\]\s*=\s*\{"
)
_WRAPPER = re.compile(
    r"const\s+WrapperTypeInfo\s+V8[A-Za-z0-9_]+::wrapper_type_info_\s*\{(?P<body>.*?)\};",
    re.DOTALL,
)
INSTALLER = re.compile(
    r"\bvoid\s+V8(?P<owner>[A-Za-z0-9_]+)::(?:Impl::)?(?P<name>Install[A-Za-z0-9_]+)\s*\("
)


PHASES = {
    "InstallUnconditionalProperties": "template",
    "InstallContextIndependentProperties": "template_late",
    "InstallContextDependentProperties": "object",
}
_FLAGS = {"None": 0, "ReadOnly": 1, "DontEnum": 2, "DontDelete": 4}


def descriptor(kind, fields, installer):
    """Decode raw fields, keeping independent getter and setter access checks."""
    result = {"phase": PHASES[installer]}
    if kind == "constant":
        (expression,) = fields
        return dict(result, expression=expression)
    if kind not in ("operation", "attribute"):
        raise ValueError(f"unknown member kind {kind}")
    direct = fields[-1].startswith("direct_call=")
    result["direct_call"] = fields[-1].split("=", 1)[1] if direct else None
    data = fields[:-1] if direct else fields
    if kind == "operation":
        length, callback, arity, flags, location, world, receiver, cross, effect = data
        if length != f"length={arity}" or not arity.isdecimal():
            raise ValueError(f"invalid generated arity {arity}")
        result.update(callback=callback, length=int(arity))
    else:
        getter, setter, flags, location, world, receiver, cross, write, effect, cache = data
        result.update(
            getter=getter,
            setter=None if setter == "nullptr" else setter,
            setter_cross_origin=_check(write, "CrossOrigin"),
            cached_accessor=_enum(
                cache,
                "V8PrivateProperty::CachedAccessor",
                ("None", "WindowDocument", "WindowProxy"),
            ),
        )
    result["location"] = _enum(
        location, "IDLMemberInstaller::FlagLocation", ("Prototype", "Instance", "Interface")
    ).lower()
    result["world"] = _enum(
        world, "IDLMemberInstaller::FlagWorld", ("MainWorld", "NonMainWorlds", "AllWorlds")
    ).lower()
    mask = 0
    flag_names = []
    if not flags.startswith("unsigned(") or not flags.endswith(")"):
        raise ValueError(f"invalid property flags {flags}")
    for token in flags[9:-1].split("|"):
        name = token.strip().removeprefix("v8::")
        mask |= _FLAGS[name]
        if name != "None":
            flag_names.append(name)
    result.update(
        property_flags=mask,
        property_flag_names=flag_names,
        receiver=_check(receiver, "Receiver"),
        cross_origin=_check(cross, "CrossOrigin"),
        side_effect=_enum(effect, "v8::SideEffectType", ("HasSideEffect", "HasNoSideEffect")),
    )
    return result


def _check(token, kind):
    return _enum(token, f"IDLMemberInstaller::Flag{kind}Check", ("Check", "DoNotCheck"))


def _enum(token, prefix, choices):
    for name in choices:
        if token == f"unsigned({prefix}::k{name})":
            return name
    raise ValueError(f"unknown {prefix} token {token}")


def interface_name(text: str) -> str | None:
    match = _WRAPPER.search(text)
    if not match:
        return None
    name = re.search(r'"([A-Za-z_][A-Za-z0-9_]*)"\s*,', match.group("body"))
    return name.group(1) if name else None


def extract_constructor_evidence(text: str, source_file: str) -> dict[str, object] | None:
    """Read interface-template constructor installation and observable function length."""
    interface = interface_name(text)
    if interface is None:
        implementation = re.search(
            r"void\s+V8([A-Za-z0-9_]+)::Impl::InstallInterfaceTemplate\s*\(", text
        )
        interface = implementation.group(1) if implementation else None
    if not interface:
        return None
    method = re.search(
        rf"void\s+V8{re.escape(interface)}::(?:Impl::)?InstallInterfaceTemplate\s*\([^)]*\)\s*\{{",
        text,
    )
    if not method:
        return None
    next_method = re.search(rf"\n(?:void|bool)\s+V8{re.escape(interface)}::", text[method.end() :])
    end = method.end() + next_method.start() if next_method else len(text)
    body = text[method.end() : end]
    handler = re.search(r"interface_function_template->SetCallHandler\(([^)]+)\)", body)
    length = re.search(r"interface_function_template->SetLength\((\d+)\)", body)
    if not handler or not length:
        return None
    line = text.count("\n", 0, method.start()) + 1
    return {
        "interface": interface,
        "handler": handler.group(1).strip(),
        "length": int(length.group(1)),
        "source": {"file": source_file.replace("\\", "/"), "line": line},
    }


def merge_constructor_evidence(
    interfaces: list[dict[str, object]],
    evidence: list[dict[str, object]],
) -> None:
    """Attach generated interface-constructor setup to source-declared constructors."""
    by_name = {str(interface["name"]): interface for interface in interfaces}
    seen: set[str] = set()
    for row in evidence:
        name = str(row["interface"])
        interface = by_name.get(name)
        if interface is None:
            continue
        if not interface["constructors"]:
            continue
        if row["handler"] != "ConstructorCallback":
            raise ValueError(
                f"{name}: IDL declares constructor but generated interface template uses {row['handler']} "
                f"at {row['source']['file']}:{row['source']['line']}"
            )
        expected_length = min(item["required_arguments"] for item in interface["constructors"])
        if row["length"] != expected_length:
            raise ValueError(
                f"{name}: generated constructor length {row['length']} conflicts with IDL overloads "
                f"(expected {expected_length}) at {row['source']['file']}:{row['source']['line']}"
            )
        if name in seen:
            raise ValueError(
                f"conflicting generated constructor evidence for {name} at {row['source']['file']}"
            )
        seen.add(name)
        interface["constructor_binding"].append(
            {
                "handler": row["handler"],
                "length": row["length"],
                "source": row["source"],
            }
        )
    missing = sorted(
        str(interface["name"])
        for interface in interfaces
        if interface["constructors"] and str(interface["name"]) not in seen
    )
    if missing:
        raise ValueError(
            f"IDL constructors have no generated interface-template evidence: {', '.join(missing)}"
        )


def _matching_brace(text: str, opening: int) -> int:
    depth = 0
    quote = ""
    escaped = False
    for index in range(opening, len(text)):
        char = text[index]
        if quote:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = ""
            continue
        if char in "\"'":
            quote = char
        elif char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return index
    raise ValueError("unterminated generated C++ initializer")


def _rows(text: str) -> list[tuple[str, int]]:
    result = []
    index = 0
    while index < len(text):
        opening = text.find("{", index)
        if opening < 0:
            break
        closing = _matching_brace(text, opening)
        row = text[opening + 1 : closing]
        if re.match(r'\s*(?:\{\s*)?"[^"\\]*(?:\\.[^"\\]*)*"\s*,', row):
            result.append((row, opening))
        index = closing + 1
    return result


def _split_fields(row: str) -> list[str]:
    result = []
    start = 0
    parens = brackets = braces = 0
    quote = ""
    escaped = False
    for index, char in enumerate(row):
        if quote:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = ""
            continue
        if char in "\"'":
            quote = char
        elif char == "(":
            parens += 1
        elif char == ")":
            parens -= 1
        elif char == "[":
            brackets += 1
        elif char == "]":
            brackets -= 1
        elif char == "{":
            braces += 1
        elif char == "}":
            braces -= 1
        elif char == "," and parens == brackets == braces == 0:
            result.append(row[start:index].strip())
            start = index + 1
    result.append(row[start:].strip())
    return result


_HOOK = re.compile(
    r"(\w+_template)->(SetHandler|SetAccessCheckCallbackAndHandler|SetImmutableProto|MarkAsUndetectable)\((.*?)\);",
    re.S,
)


def _template_hooks(text, source, interfaces):
    for match in _HOOK.finditer(text):
        method = next(reversed(list(INSTALLER.finditer(text, 0, match.start()))), None)
        if method is None:
            raise ValueError(f"{source}: template hook outside installer")
        owner = interface_name(text) or method["owner"]
        if owner not in interfaces:
            raise ValueError(f"{source}: unknown template owner {owner}")
        target, call, args = match.groups()
        args = re.sub(r"//[^\n]*", "", args)
        row = {
            "target": target,
            "call": call,
            "source": {"file": source, "line": text.count("\n", 0, match.start()) + 1},
        }
        if call == "SetAccessCheckCallbackAndHandler":
            row["access_check"] = args.split(",", 1)[0].strip()
        for arg in _split_fields(args):
            if not arg.startswith("v8::"):
                continue
            kind, _, body = arg.partition("PropertyHandlerConfiguration(")
            fields = _split_fields(body[:-1])
            keys = ["getter", "setter", "query", "deleter", "enumerator", "definer", "descriptor"]
            if kind == "v8::Indexed":
                # Blink 145 passes data and flags directly after descriptor.
                if len(fields) == 9 and fields[7] == "v8::Local<v8::Value>()":
                    fields[7:7] = ["nullptr", "nullptr"]
                keys.extend(["index_of", "iterable_to_list"])
            keys.extend(["data", "flags"])
            row[kind[4:].lower()] = dict(zip(keys, fields, strict=True))
        if "Handler" in call and not ("named" in row or "indexed" in row):
            raise ValueError(f"{source}: unrecognized handler {args}")
        interfaces[owner].setdefault("template_hooks", []).append(row)


def extract_binding_evidence(text: str, source_file: str) -> list[dict[str, object]]:
    """Read installation rows from one Chromium-generated V8 binding source."""
    evidence = []
    wrapper = interface_name(text)
    for table in _TABLE.finditer(text):
        category = table.group("category")
        close = _matching_brace(text, table.end() - 1)
        body = text[table.end() : close]
        method = next(reversed(list(INSTALLER.finditer(text, 0, table.start()))), None)
        if method is None:
            raise ValueError(f"{source_file}: no enclosing installer for {table['table']}")
        installer = method["name"]
        interface = wrapper or method["owner"]
        call = re.match(
            r'[^{}]*?IDLMemberInstaller::Install\w+\([^;]*?"(\w+)"\s*,\s*'
            + table["table"]
            + r"\s*\)",
            text[close + 1 :],
        )
        if call and call[1] != interface:
            raise ValueError(f"{source_file}: {interface} conflicts with table owner {call[1]}")
        for row, offset in _rows(body):
            direct_call = None
            if "NoAllocDirectCall" in category:
                leading = len(row) - len(row.lstrip())
                if row[leading : leading + 1] == "{":
                    nested_close = _matching_brace(row, leading)
                    direct_call = row[nested_close + 1 :].strip().lstrip(",").strip()
                    row = row[leading + 1 : nested_close]
            fields = _split_fields(row)
            name_match = re.match(r'"((?:[^"\\]|\\.)*)"$', fields[0])
            if not name_match:
                raise ValueError(f"{source_file}: invalid member name {fields[0]}")
            name = bytes(name_match.group(1), "utf-8").decode("unicode_escape")
            if category == "ConstantValue":
                kind, location, world = "constant", "constant_table", "all"
            else:
                kind = (
                    "operation"
                    if category in {"Operation", "NoAllocDirectCallOperation"}
                    else "attribute"
                )
                location_match = re.search(r"FlagLocation::k([A-Za-z]+)", row)
                world_match = re.search(r"FlagWorld::k([A-Za-z]+)", row)
                location = location_match.group(1).lower() if location_match else "unknown"
                world = world_match.group(1).lower() if world_match else "unknown"
            line = text.count("\n", 0, table.end() + offset) + 1
            descriptor_fields = fields[1:]
            if category in {"Operation", "NoAllocDirectCallOperation"} and len(fields) > 2:
                try:
                    arity = int(fields[2])
                except ValueError:
                    arity = -1
                descriptor_fields.insert(0, f"length={arity}")
            if direct_call:
                descriptor_fields.append(f"direct_call={direct_call}")
            evidence.append(
                {
                    "interface": interface,
                    "kind": kind,
                    "name": name,
                    "location": location,
                    "world": world,
                    "installer": installer,
                    "source": {"file": source_file.replace("\\", "/"), "line": line},
                    "fields": descriptor_fields,
                }
            )
    return evidence


def merge_binding_evidence(
    interfaces: list[dict[str, object]],
    evidence: list[dict[str, object]],
    definitions: list[dict[str, object]] | None = None,
) -> tuple[list[dict[str, object]], list[dict[str, object]]]:
    """Attach rows or retain complete records for synthetic and unmatched entries."""
    by_name = {interface["name"]: interface for interface in interfaces}
    by_name.update(
        {
            definition["name"]: definition
            for definition in definitions or ()
            if definition["kind"] == "enum"
        }
    )
    unmatched: list[dict[str, object]] = []
    synthetic: list[dict[str, object]] = []
    seen: dict[tuple[str, str, str, str, str, str], tuple[str, ...]] = {}
    for row in evidence:
        interface_name = str(row["interface"])
        kind = str(row["kind"])
        name = str(row["name"])
        key = (
            interface_name,
            kind,
            name,
            str(row["location"]),
            str(row["installer"]),
            str(row["world"]),
        )
        fields = tuple(row["fields"])
        semantic_fields = tuple(field for field in fields if not field.startswith("direct_call="))
        previous = seen.get(key)
        if previous is not None and previous != semantic_fields:
            raise ValueError(
                f"conflicting generated binding evidence for {interface_name}.{name} "
                f"({kind}, {row['installer']}, {row['world']}) at {row['source']['file']}"
            )
        seen[key] = semantic_fields
        try:
            details = descriptor(kind, fields, row["installer"])
        except (KeyError, ValueError, IndexError) as error:
            raise ValueError(f"{row['source']}: {interface_name}.{name}: {error}") from error
        normalized = {
            "interface": interface_name,
            "kind": kind,
            "name": name,
            "descriptor": details,
            "location": str(row["location"]),
            "world": str(row["world"]),
            "installer": str(row["installer"]),
            "source": row["source"],
            "fields": list(fields),
        }
        interface = by_name.get(interface_name)
        member = None
        target_special = None
        if interface is not None:
            if interface.get("kind") == "enum" and kind == "constant":
                member = next((item for item in interface["values"] if item["name"] == name), None)
            else:
                is_static = row["location"] == "interface" or kind == "constant"
                member = next(
                    (
                        item
                        for item in interface.get("members", ())
                        if item["kind"] == kind
                        and item["name"] == name
                        and item["static"] == is_static
                    ),
                    None,
                )
            if member is None:
                generated_by_special = {
                    "iterable": {"entries", "forEach", "keys", "values"},
                    "async_iterable": {"entries", "forEach", "keys", "values"},
                    "maplike": {
                        "size",
                        "clear",
                        "delete",
                        "entries",
                        "forEach",
                        "get",
                        "has",
                        "keys",
                        "set",
                        "values",
                    },
                    "setlike": {
                        "size",
                        "add",
                        "clear",
                        "delete",
                        "entries",
                        "forEach",
                        "has",
                        "keys",
                        "values",
                    },
                    "stringifier": {"toString"},
                }
                target_special = next(
                    (
                        special
                        for special in interface.get("specials", ())
                        if name in generated_by_special.get(special["kind"], set())
                        and (kind == "operation" or (kind == "attribute" and name == "size"))
                    ),
                    None,
                )
        if member is None:
            if target_special is not None:
                member = target_special
            elif interface is None and interface_name.startswith(
                ("SyncIterator_", "AsyncIterator_")
            ):
                synthetic.append(normalized)
                continue
            else:
                unmatched.append(normalized)
                continue
        del normalized["interface"]
        member.setdefault("binding_evidence", []).append(normalized)
    return unmatched, synthetic


def collect_evidence(generated_files, bindings_dir, interfaces, definitions):
    evidence = []
    by_name = {item["name"]: item for item in interfaces}
    constructor_evidence = []
    table_count = 0
    for path in generated_files:
        text = path.read_text(encoding="utf-8")
        relative_path = path.relative_to(bindings_dir).as_posix()
        table_count += len(_TABLE.findall(text))
        _template_hooks(text, relative_path, by_name)
        evidence.extend(extract_binding_evidence(text, relative_path))
        if row := extract_constructor_evidence(text, relative_path):
            constructor_evidence.append(row)
    merge_constructor_evidence(interfaces, constructor_evidence)
    unmatched, synthetic_evidence = merge_binding_evidence(interfaces, evidence, definitions)
    return {
        "generated_files": len(generated_files),
        "installer_tables": table_count,
        "binding_evidence": len(evidence),
        "matched_evidence": len(evidence) - len(unmatched) - len(synthetic_evidence),
        "synthetic_iterator_evidence": len(synthetic_evidence),
        "synthetic_iterator_records": synthetic_evidence,
        "unmatched_evidence": unmatched,
    }
