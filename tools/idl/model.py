"""Offline compiler contract. No archive encoding, environment or runtime routes."""

from typing import Literal, NotRequired, TypedDict


class Type(TypedDict):
    kind: Literal[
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
    ]
    name: NotRequired[str]
    inner: NotRequired["Type"]
    members: NotRequired[list["Type"]]
    key: NotRequired["Type"]
    value: NotRequired["Type"]
    annotations: NotRequired[list[str]]


class Argument(TypedDict):
    name: str
    type: Type
    optionality: Literal["required", "optional", "variadic"]
    default: str | None
    extended_attributes: list[str]


class Signature(TypedDict):
    arguments: list[Argument]
    required_arguments: int
    return_type: NotRequired[Type]  # absent for constructors
    extended_attributes: NotRequired[list[str]]
    exposure: NotRequired[list[str]]


class Declaration(TypedDict):
    name: str
    declared_in: str
    static: bool
    exposure: list[str]
    extended_attributes: list[str]


class Attribute(Declaration):
    kind: Literal["attribute"]
    type: Type
    readonly: bool
    stringifier: bool


class Operation(Declaration):
    kind: Literal["operation"]
    special: Literal["", "getter", "setter", "deleter", "stringifier"]
    overloads: list[Signature]


class Constant(Declaration):
    kind: Literal["constant"]
    type: Type
    value: str


class Special(TypedDict):
    kind: Literal[
        "iterable",
        "async_iterable",
        "maplike",
        "setlike",
        "indexed_named_properties",
        "stringifier",
    ]
    key_type: Type | None
    value_type: Type | None
    default_iterator: Literal["entries", "values"] | None
    extended_attributes: list[str]


class Access(TypedDict):
    receiver: bool
    cross_origin: bool
    setter_cross_origin: NotRequired[bool]
    side_effect: bool
    cached_accessor: NotRequired[Literal["None", "WindowDocument", "WindowProxy"]]


class Symbol(TypedDict):
    symbol: Literal["iterator", "asyncIterator", "toStringTag", "unscopables", "toPrimitive"]


class Property(TypedDict):
    site: Literal["interface", "prototype", "instance"]
    key: str | Symbol
    world: Literal["allworlds", "mainworld", "nonmainworlds"]
    phase: Literal["template", "template_late", "object"]
    flags: int
    access: NotRequired[Access]
    member: NotRequired[int]  # local declaration index, never a native operation ID
    special: NotRequired[int]
    unscopable: NotRequired[bool]


class Accessor(Property):
    install: Literal["accessor"]
    getter: bool
    setter: bool
    promise: NotRequired[bool]


class Method(Property):
    install: Literal["method", "array_intrinsic", "object_intrinsic"]
    length: int
    function_name: str
    promise: NotRequired[bool]


class Alias(Property):
    install: Literal["alias"]
    alias_of: str | Symbol


class Data(Property):
    install: Literal["constant", "constructor", "to_string_tag", "unscopables", "undefined"]


class Handler(TypedDict):
    site: Literal["prototype", "instance"]
    kind: Literal["indexed", "named", "immutable_proto", "undetectable"]
    access_check: bool
    operations: list[
        Literal[
            "getter",
            "setter",
            "query",
            "deleter",
            "enumerator",
            "definer",
            "descriptor",
            "index_of",
            "iterable_to_list",
        ]
    ]
    flags: list[str]


class InterfaceObject(TypedDict):
    intrinsic_parent: NotRequired[Literal["Error"]]
    shape: Literal["constructor", "no_prototype", "prototype_only", "namespace", "none"]
    global_flags: NotRequired[int]
    prototype_flags: NotRequired[int]
    length: NotRequired[int]


class NamedDefinition(TypedDict):
    name: str
    extended_attributes: list[str]


class Interface(NamedDefinition):
    kind: Literal["interface", "mixin", "namespace", "callback_interface"]
    parent: str | None
    includes: list[str]
    exposure: list[str]
    constructors: list[Signature]
    members: list[Attribute | Operation | Constant]
    specials: list[Special]
    object: InterfaceObject
    handlers: list[Handler]
    properties: list[Accessor | Method | Alias | Data]


class DictionaryField(NamedDefinition):
    type: Type
    required: bool
    default: str | None


class Dictionary(NamedDefinition):
    kind: Literal["dictionary"]
    parent: str | None
    members: list[DictionaryField]


class Enumeration(NamedDefinition):
    kind: Literal["enum"]
    values: list[str]


class Callback(NamedDefinition):
    kind: Literal["callback_function"]
    signatures: list[Signature]


class Typedef(NamedDefinition):
    kind: Literal["typedef"]
    type: Type


class ObservableArray(NamedDefinition):
    kind: Literal["observable_array"]
    element_type: Type


class Definitions(TypedDict):
    interfaces: list[Interface]
    definitions: list[Dictionary | Enumeration | Callback | Typedef | ObservableArray]
    iterators: dict[str, list[Method]]  # internal prototypes, never global constructors
