"""Read Blink installs that live outside IDLMemberInstaller tables."""

import re
from collections import defaultdict
from pathlib import Path

from tools.idl.evidence import INSTALLER, interface_name
from tools.idl.extract import _tree_digest

_INTRINSIC = re.compile(
    r"prototype_template->SetIntrinsicDataProperty\(\s*"
    r'(?:v8::Symbol::GetIterator\(isolate\)|V8AtomicString\(isolate, "(\w+)"\)),\s*'
    r"v8::kArrayProto_(\w+),\s*v8::(None|DontEnum)\);"
)
_ALIAS = re.compile(
    r'prototype_object->Get\(\s*context, V8AtomicString\(isolate, "(\w+)"\)\)'
    r"[^{}]*\{\s*prototype_object->DefineOwnProperty\(\s*context, "
    r"v8::Symbol::Get(Async)?Iterator\(isolate\), v8_value,\s*v8::DontEnum\)"
)
_UNSCOPABLE = re.compile(r"kUnscopablePropertyNames\[\] = \{([^}]*)\}")
_ARRAY_LENGTH = {"entries": 0, "keys": 0, "values": 0, "forEach": 1}
_LOCKED = (
    r"static_cast<v8::PropertyAttribute>\(\s*v8::ReadOnly \| v8::DontEnum \| v8::DontDelete\)\);"
)
_VALUE_OF = re.compile(
    r'instance_template->SetIntrinsicDataProperty\(\s*V8AtomicString\(isolate, "valueOf"\),\s*v8::kObjProto_valueOf,\s*'
    + _LOCKED
)
_TO_PRIMITIVE = re.compile(
    r"instance_template->Set\(\s*v8::Symbol::GetToPrimitive\(isolate\),\s*v8::Undefined\(isolate\),\s*"
    + _LOCKED
)


def supplemental(document, root: Path):
    paths = sorted(root.rglob("v8_*.cc"))
    if _tree_digest(paths, root) != document["sources"]["bindings_manifest_sha256"]:
        raise ValueError(f"{root}: generated bindings do not match the extraction")
    properties = defaultdict(list)
    parents = {}
    names = {}
    owners = {item["name"] for item in document["interfaces"]}
    for path in paths:
        text = path.read_text(encoding="utf-8")
        intrinsic = list(_INTRINSIC.finditer(text))
        aliases = list(_ALIAS.finditer(text))
        unscopable = _UNSCOPABLE.findall(text)
        error = text.count('V8AtomicString(isolate, "prototype"), v8::kErrorPrototype)')
        value_of = len(_VALUE_OF.findall(text))
        primitive = len(_TO_PRIMITIVE.findall(text))
        if (
            len(intrinsic) + error + value_of != text.count("->SetIntrinsicDataProperty(")
            or len(aliases) + sum(m[1] is None for m in intrinsic)
            != len(re.findall(r"v8::Symbol::Get(?:Async)?Iterator\(isolate\)", text))
            or primitive != text.count("v8::Symbol::GetToPrimitive(isolate)")
            or len(unscopable) != text.count("bindings::InstallUnscopablePropertyNames(")
        ):
            raise ValueError(f"{path}: unrecognized special installation")
        if not (intrinsic or aliases or unscopable or error or value_of or primitive):
            continue
        installer = INSTALLER.search(text)
        owner = interface_name(text) or (installer and installer["owner"])
        if owner not in owners:
            raise ValueError(f"{path}: unknown special owner {owner}")
        rows = properties[owner]
        if error:
            parents[owner] = "Error"
        if value_of:
            rows.append(
                dict(
                    site="instance",
                    world="allworlds",
                    phase="template",
                    key="valueOf",
                    flags=7,
                    install="object_intrinsic",
                    function_name="valueOf",
                    length=0,
                )
            )
        if primitive:
            rows.append(
                dict(
                    site="instance",
                    world="allworlds",
                    phase="template",
                    key={"symbol": "toPrimitive"},
                    flags=7,
                    install="undefined",
                )
            )
        for match in intrinsic:
            name, method, flags = match.groups()
            if method != (name or "values") or method not in _ARRAY_LENGTH:
                raise ValueError(f"{path}: unsupported array intrinsic {match[0]}")
            rows.append(
                dict(
                    site="prototype",
                    world="allworlds",
                    phase="template",
                    key=name or {"symbol": "iterator"},
                    flags=2 if flags == "DontEnum" else 0,
                    install="array_intrinsic",
                    function_name=method,
                    length=_ARRAY_LENGTH[method],
                )
            )
        for match in aliases:
            method, asynchronous = match.groups()
            symbol = "asyncIterator" if asynchronous else "iterator"
            rows.append(
                dict(
                    site="prototype",
                    world="allworlds",
                    phase="object",
                    flags=2,
                    key={"symbol": symbol},
                    install="alias",
                    alias_of=method,
                )
            )
        for block in unscopable:
            if owner in names:
                raise ValueError(f"{path}: duplicate unscopables table")
            names[owner] = set(re.findall(r'"(\w+)"', block))
            rows.append(
                dict(
                    site="prototype",
                    world="allworlds",
                    phase="object",
                    flags=3,
                    key={"symbol": "unscopables"},
                    install="unscopables",
                )
            )
    return properties, names, parents


def handlers(interface):
    for hook in interface.get("template_hooks", []):
        site = hook["target"].removesuffix("_template")
        if site not in ("prototype", "instance"):
            raise ValueError(f"{hook['source']}: unsupported handler site {site}")
        if hook["call"] in ("SetImmutableProto", "MarkAsUndetectable"):
            kind = "immutable_proto" if hook["call"] == "SetImmutableProto" else "undetectable"
            yield dict(site=site, kind=kind, access_check=False, operations=[], flags=[])
        for kind in ("named", "indexed"):
            if kind not in hook:
                continue
            data = hook[kind]
            flags = re.findall(r"v8::PropertyHandlerFlags::k(\w+)", data["flags"])
            if (
                not flags
                or set(flags) - {"None", "HasNoSideEffect", "OnlyInterceptStrings", "NonMasking"}
                or data["data"] != "v8::Local<v8::Value>()"
            ):
                raise ValueError(f"{hook['source']}: unsupported handler data")
            operations = sorted(
                k for k, v in data.items() if k not in ("flags", "data") and v != "nullptr"
            )
            yield dict(
                site=site,
                kind=kind,
                access_check="access_check" in hook,
                operations=operations,
                flags=[] if flags == ["None"] else flags,
            )
