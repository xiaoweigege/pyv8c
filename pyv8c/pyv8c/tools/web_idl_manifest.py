"""Authoritative Web IDL member manifest from Chromium's Web IDL Database.

The generated ``web_idl_database.pickle`` is Chromium's own merged Web IDL model: partial
interfaces, mixins and generated iterator interfaces are already resolved there.  The
extractor reads it as the expected set of definitions and members, then reconciles the
generated C++ bindings against that set in both directions.
"""
from __future__ import annotations

import sys
from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path


class ManifestError(ValueError):
    """The Web IDL Database is missing, unreadable, or does not match its schema."""


@dataclass(frozen=True)
class MemberSpec:
    name: str
    kind: str
    is_static: bool


@dataclass(frozen=True)
class DefinitionManifest:
    name: str
    kind: str
    parent: str | None
    exposed_in: tuple[str, ...]
    attributes: tuple[MemberSpec, ...]
    operations: tuple[MemberSpec, ...]
    constants: tuple[MemberSpec, ...]
    constructors: int
    legacy_factories: tuple[str, ...]
    aliases: tuple[str, ...]
    iterable: str | None
    sync_iterator: str | None
    async_iterator: str | None
    stringifier: bool

    @property
    def has_runtime_exposure(self) -> bool:
        return bool(self.exposed_in)


@dataclass(frozen=True)
class WebIdlManifest:
    definitions: dict[str, DefinitionManifest]
    #: Every definition Chromium knows, including unexposed callback interfaces that do
    #: not generate a wrapper.  Used for the reverse direction only.
    known_definitions: frozenset[str]
    callback_interfaces: frozenset[str]
    synthetic_iterators: dict[str, str]
    aliases: frozenset[str]
    legacy_factories: frozenset[str]
    construct_names: frozenset[str]
    counts: dict[str, int]
    database_path: str
    database_sha256: str


def default_scripts_dir(chromium_root: Path) -> Path:
    return (Path(chromium_root) / "src" / "third_party" / "blink" / "renderer"
            / "bindings" / "scripts")


def _scripts_dir_from_database(path: Path) -> Path | None:
    # .../src/out/<build>/gen/third_party/blink/renderer/bindings/web_idl_database.pickle
    for parent in path.parents:
        candidate = parent / "third_party" / "blink" / "renderer" / "bindings" / "scripts"
        if candidate.is_dir():
            return candidate
    return None


def _load_web_idl(scripts_dir: Path):
    if not scripts_dir.is_dir():
        raise ManifestError(f"Chromium Web IDL scripts directory not found: {scripts_dir}")
    inserted = False
    text = str(scripts_dir)
    if text not in sys.path:
        sys.path.insert(0, text)
        inserted = True
    try:
        import web_idl  # type: ignore
    except Exception as exc:
        raise ManifestError(f"cannot import Chromium web_idl from {scripts_dir}: {exc}") from exc
    finally:
        if inserted:
            try:
                sys.path.remove(text)
            except ValueError:
                pass
    return web_idl


def _extended_attribute_names(item) -> set[str]:
    attrs = getattr(item, "extended_attributes", None)
    if attrs is None:
        return set()
    try:
        return set(attrs.keys())
    except Exception:
        return set()


def _is_exposed(item) -> tuple[bool, tuple[str, ...]]:
    exposure = getattr(item, "exposure", None)
    if exposure is None:
        return False, ()
    names = []
    for entry in getattr(exposure, "global_names_and_features", ()) or ():
        name = getattr(entry, "global_name", None)
        if isinstance(name, str) and name:
            names.append(name)
    return bool(names), tuple(sorted(set(names)))


def _member_specs(items, kind: str, *, skip_empty: bool = False) -> tuple[MemberSpec, ...]:
    found = []
    seen = set()
    for item in items or ():
        name = getattr(item, "identifier", "")
        if skip_empty and not name:
            continue
        if not isinstance(name, str) or not name:
            continue
        spec = MemberSpec(name=name, kind=kind, is_static=bool(getattr(item, "is_static", False)))
        key = (spec.name, spec.kind, spec.is_static)
        if key not in seen:
            seen.add(key)
            found.append(spec)
    return tuple(found)


def _iterable_kind(item) -> str | None:
    if getattr(item, "async_iterable", None) is not None:
        return "async"
    if getattr(item, "iterable", None) is not None:
        return "indexed"
    if getattr(item, "maplike", None) is not None:
        return "pair"
    if getattr(item, "setlike", None) is not None:
        return "set"
    return None


def _definition(item, kind: str, *, exposed_callback: bool) -> DefinitionManifest:
    attrs = list(_member_specs(getattr(item, "attributes", ()), "attribute"))
    # Callback interfaces are callable objects; their operation is the call entry point,
    # not a property installed on the wrapper, so it is not a baseline member.
    operations = ([] if kind == "callback_interface" else
                  list(_member_specs(getattr(item, "operations", ()), "operation", skip_empty=True)))
    constants = list(_member_specs(getattr(item, "constants", ()), "constant"))
    for part_name in ("iterable", "maplike", "setlike", "async_iterable"):
        part = getattr(item, part_name, None)
        if part is None:
            continue
        attrs.extend(_member_specs(getattr(part, "attributes", ()), "attribute"))
        operations.extend(_member_specs(getattr(part, "operations", ()), "operation", skip_empty=True))
        constants.extend(_member_specs(getattr(part, "constants", ()), "constant"))
    def _unique(specs):
        seen = set()
        result = []
        for spec in specs:
            key = (spec.name, spec.kind, spec.is_static)
            if key not in seen:
                seen.add(key)
                result.append(spec)
        return tuple(result)
    stringifier = getattr(item, "stringifier", None)
    if stringifier is not None:
        operation = getattr(stringifier, "operation", None)
        name = getattr(operation, "identifier", None) or "toString"
        operations.append(MemberSpec(name=name, kind="operation", is_static=False))
    attrs, operations, constants = _unique(attrs), _unique(operations), _unique(constants)
    exposed, exposed_in = _is_exposed(item)
    if kind == "callback_interface" and not exposed_callback:
        exposed_in = ()
    parent = getattr(item, "inherited", None)
    parent_name = getattr(parent, "identifier", None) if parent is not None else None
    aliases = tuple(sorted(
        alias.identifier for alias in (getattr(item, "legacy_window_aliases", ()) or ())
        if isinstance(getattr(alias, "identifier", None), str)))
    factories = tuple(sorted(
        factory.identifier for factory in (getattr(item, "legacy_factory_functions", ()) or ())
        if isinstance(getattr(factory, "identifier", None), str)))
    sync_iterator = None
    async_iterator = None
    if kind == "interface":
        sync_iterator = f"SyncIterator_{item.identifier}" if getattr(item, "iterable", None) or getattr(item, "maplike", None) or getattr(item, "setlike", None) else None
        async_iterator = f"AsyncIterator_{item.identifier}" if getattr(item, "async_iterable", None) is not None else None
    return DefinitionManifest(
        name=item.identifier,
        kind=kind,
        parent=parent_name if isinstance(parent_name, str) else None,
        exposed_in=exposed_in,
        attributes=attrs,
        operations=operations,
        constants=constants,
        constructors=len(getattr(item, "constructors", ()) or ()),
        legacy_factories=factories,
        aliases=aliases,
        iterable=_iterable_kind(item) if kind == "interface" else None,
        sync_iterator=sync_iterator,
        async_iterator=async_iterator,
        stringifier=stringifier is not None,
    )


def load_web_idl_manifest(database_path: Path, scripts_dir: Path | None = None) -> WebIdlManifest:
    database_path = Path(database_path)
    if not database_path.is_file():
        raise ManifestError(
            f"Chromium Web IDL Database not found: {database_path}; generate bindings or pass"
            " --web-idl-database pointing at web_idl_database.pickle")
    scripts = Path(scripts_dir) if scripts_dir is not None else _scripts_dir_from_database(database_path)
    if scripts is None or not scripts.is_dir():
        raise ManifestError(
            f"cannot locate Chromium Web IDL scripts for {database_path}; pass"
            " --chromium-root pointing at the checkout that built the database")
    web_idl = _load_web_idl(scripts)
    try:
        database = web_idl.Database.read_from_file(str(database_path))
    except Exception as exc:
        raise ManifestError(f"cannot read Chromium Web IDL Database {database_path}: {exc}") from exc

    definitions: dict[str, DefinitionManifest] = {}
    known = set()
    callbacks = set()
    for item in database.interfaces:
        definition = _definition(item, "interface", exposed_callback=False)
        definitions[item.identifier] = definition
        known.add(item.identifier)
    for item in database.namespaces:
        definition = _definition(item, "namespace", exposed_callback=False)
        definitions[item.identifier] = definition
        known.add(item.identifier)
    for item in database.callback_interfaces:
        callbacks.add(item.identifier)
        known.add(item.identifier)
        exposed, _ = _is_exposed(item)
        if exposed:
            definitions[item.identifier] = _definition(item, "callback_interface", exposed_callback=True)

    synthetic_iterators: dict[str, str] = {}
    for collection, prefix in ((database.sync_iterators, "SyncIterator_"),
                               (database.async_iterators, "AsyncIterator_")):
        for iterator in collection:
            owner = getattr(getattr(iterator, "interface", None), "identifier", None)
            expected_prefix = "AsyncIterator_" if prefix.startswith("Async") else "SyncIterator_"
            if not isinstance(iterator.identifier, str) or not iterator.identifier.startswith(expected_prefix):
                raise ManifestError(f"unexpected generated iterator identifier {iterator.identifier!r}")
            if not isinstance(owner, str) or owner not in definitions:
                raise ManifestError(f"generated iterator {iterator.identifier!r} has unknown owner {owner!r}")
            parent = definitions[owner]
            if expected_prefix == "SyncIterator_":
                if parent.iterable is None and parent.sync_iterator is None:
                    raise ManifestError(f"generated iterator {iterator.identifier!r} has no sync iterable owner")
            elif parent.async_iterator is None:
                raise ManifestError(f"generated iterator {iterator.identifier!r} has no async iterable owner")
            if iterator.identifier != f"{prefix}{owner}":
                raise ManifestError(
                    f"generated iterator {iterator.identifier!r} does not match owner {owner!r}")
            synthetic_iterators[iterator.identifier] = owner

    aliases = frozenset(alias for definition in definitions.values() for alias in definition.aliases)
    legacy_factories = frozenset(factory for definition in definitions.values()
                                 for factory in definition.legacy_factories)
    construct_names = set(aliases) | set(legacy_factories)
    for definition in definitions.values():
        if not definition.has_runtime_exposure:
            continue
        # LegacyNoInterfaceObject suppresses the global constructor even when exposed.
        if "LegacyNoInterfaceObject" in _definition_extended_attributes(database, definition.name):
            continue
        construct_names.add(definition.name)

    raw = database_path.read_bytes()
    counts = {
        "interfaces": len(database.interfaces),
        "namespaces": len(database.namespaces),
        "callback_interfaces": len(database.callback_interfaces),
        "dictionaries": len(database.dictionaries),
        "enumerations": len(database.enumerations),
        "sync_iterators": len(database.sync_iterators),
        "async_iterators": len(database.async_iterators),
        "reconciled_definitions": len(definitions),
        "synthetic_iterators": len(synthetic_iterators),
    }
    return WebIdlManifest(
        definitions=definitions,
        known_definitions=frozenset(known),
        callback_interfaces=frozenset(callbacks),
        synthetic_iterators=synthetic_iterators,
        aliases=aliases,
        legacy_factories=legacy_factories,
        construct_names=frozenset(construct_names),
        counts=counts,
        database_path=str(database_path),
        database_sha256=sha256(raw).hexdigest(),
    )


def _definition_extended_attributes(database, name: str) -> set[str]:
    try:
        item = database.find(name)
    except Exception:
        return set()
    return _extended_attribute_names(item) if item is not None else set()


def main(argv: list[str] | None = None) -> int:
    import argparse
    import json

    parser = argparse.ArgumentParser(
        description="Summarize Chromium's Web IDL Database as a member manifest.")
    parser.add_argument("database", type=Path,
                        help="path to web_idl_database.pickle")
    parser.add_argument("--chromium-root", type=Path, default=None,
                        help="Chromium checkout that provides bindings/scripts/web_idl")
    args = parser.parse_args(argv)
    scripts = default_scripts_dir(args.chromium_root) if args.chromium_root else None
    try:
        manifest = load_web_idl_manifest(args.database, scripts)
    except ManifestError as exc:
        print(str(exc), file=sys.stderr)
        return 1
    print(json.dumps({
        "database_path": manifest.database_path,
        "database_sha256": manifest.database_sha256,
        "counts": manifest.counts,
    }, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
