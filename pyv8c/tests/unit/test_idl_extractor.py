import copy
import json
from pathlib import Path

import pytest

from pyv8c.engine.idl import DefinitionKind, Idl
from pyv8c.tools import extract_idl
from pyv8c.tools.extract_idl import (
    _constant_definitions,
    _idl_handler_findings,
    _idl_property_families,
    extract_constants,
    extract_template,
    write_idl,
)


def _bundled_baseline_document():
    idl = Idl.load(profile=None)
    return {"idl": dict(idl.metadata), "interfaces": copy.deepcopy(dict(idl.interfaces))}


def test_generated_installation_phases_are_preserved():
    table = '''static const IDLMemberInstaller::AttributeConfig kAttributeTable[] = {
      {"%s", GetterCallback, nullptr, unsigned(v8::None),
       unsigned(IDLMemberInstaller::FlagLocation::kPrototype),
       unsigned(IDLMemberInstaller::FlagWorld::kAllWorlds),
       unsigned(IDLMemberInstaller::FlagReceiverCheck::kCheck),
       unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck),
       unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck),
       unsigned(v8::SideEffectType::kHasNoSideEffect),
       unsigned(V8PrivateProperty::CachedAccessor::kNone)}
    };'''
    text = ('void V8Fixture::InstallUnconditionalProperties() {' + table % 'early' + '}'
            + 'void V8Fixture::Impl::InstallContextIndependentProperties() {' + table % 'later' + '}'
            + 'void V8Fixture::InstallContextDependentProperties() {' + table % 'context' + '}')
    members = extract_idl.extract_members(text)['prototype']
    assert [(m['name'], m.get('install_phase', 'template')) for m in members] == [
        ('early', 'template'), ('later', 'template_late'), ('context', 'object')]


def test_invalid_member_installation_phase_is_rejected():
    from pyv8c.engine.idl import IDL_VERSION, _read_document
    document = {'idl': {'version': IDL_VERSION}, 'interfaces': {
        'Fixture': {'members': {'prototype': [{'name': 'x', 'install_phase': 'unknown'}]}}
    }}
    with pytest.raises(ValueError, match='installation phase'):
        _read_document(document)


def test_balanced_binding_tables_extract_all_locations_and_descriptors():
    text = r'''
const WrapperTypeInfo V8Fixture::wrapper_type_info_{
  gin::kEmbedderBlink, V8Fixture::InstallInterfaceTemplate, nullptr,
  "Fixture", V8EventTarget::GetWrapperTypeInfo(), 1, 2,
};
void GetterCallback(const v8::FunctionCallbackInfo<v8::Value>& info) {}
void SetterCallback(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto&& value = NativeValueTraits<IDLBoolean>::ArgumentValue(isolate, 0, info[0], exception_state);
}
void RunOperationCallback(const v8::FunctionCallbackInfo<v8::Value>& info) {
  if (UNLIKELY(info.Length() < 1)) { exception_state.ThrowTypeError(ExceptionMessages::NotEnoughArguments(1, info.Length())); }
  auto&& value = NativeValueTraits<IDLString>::ArgumentValue(isolate, 0, info[0], exception_state);
  if (foo({1, 2})) { bar(); }
}
static const IDLMemberInstaller::AttributeConfig kAttributeTable[] = {
  {"readonly", GetterCallback, nullptr, unsigned(v8::None), unsigned(IDLMemberInstaller::FlagLocation::kPrototype), unsigned(IDLMemberInstaller::FlagWorld::kAllWorlds), unsigned(IDLMemberInstaller::FlagReceiverCheck::kCheck), unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck), unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck), unsigned(v8::SideEffectType::kHasNoSideEffect), unsigned(V8PrivateProperty::CachedAccessor::kNone)},
  {"value", GetterCallback, SetterCallback, unsigned(v8::None), unsigned(IDLMemberInstaller::FlagLocation::kInstance), unsigned(IDLMemberInstaller::FlagWorld::kAllWorlds), unsigned(IDLMemberInstaller::FlagReceiverCheck::kCheck), unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kDoNotCheck), unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck), unsigned(v8::SideEffectType::kHasSideEffect), unsigned(V8PrivateProperty::CachedAccessor::kNone)},
};
static const IDLMemberInstaller::OperationConfig kOperationTable[] = {
  {"run", RunOperationCallback, 1, unsigned(v8::None), unsigned(IDLMemberInstaller::FlagLocation::kInterface), unsigned(IDLMemberInstaller::FlagWorld::kAllWorlds), unsigned(IDLMemberInstaller::FlagReceiverCheck::kDoNotCheck), unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kDoNotCheck), unsigned(v8::SideEffectType::kHasSideEffect)},
};
static const IDLMemberInstaller::ConstantValueConfig kConstantValueTable[] = {
  {"ANSWER", Fixture::Constant::kAnswer},
};
'''
    members = extract_idl.extract_members(text)
    assert [item["name"] for item in members["prototype"]] == ["readonly"]
    assert members["prototype"][0]["side_effect"] == "HasNoSideEffect"
    assert members["prototype"][0]["cached_accessor"] == "None"
    assert members["instance"][0]["cross_origin_get"] == "DoNotCheck"
    assert members["instance"][0]["cross_origin_set"] == "Check"
    assert members["instance"][0]["setter"] == "SetterCallback"
    assert members["instance"][0]["setter_signature"]["parameters"][0]["idl_type"] == "IDLBoolean"
    assert members["interface"][0]["name"] == "run"
    assert members["interface"][0]["signature"]["required"] == 1
    assert members["interface"][0]["signature"]["parameters"][0]["idl_type"] == "IDLString"
    assert members["interface"][1]["kind"] == "constant"


def test_generated_constant_expression_resolves_from_header(tmp_path):
    header = tmp_path / "v8_gpu_buffer_usage.h"
    header.write_text(
        "class V8GPUBufferUsage { public: class Constant { public: "
        "static constexpr uint32_t kMapRead = 1; "
        "static constexpr uint32_t kCopySrc = 1 << 2; }; };",
        encoding="utf-8",
    )
    members = {"instance": [], "prototype": [], "interface": [{
        "name": "COPY_SRC", "kind": "constant",
        "value": "V8GPUBufferUsage::Constant::kCopySrc",
    }]}
    definitions = _constant_definitions(tmp_path)
    constants = extract_constants(members, definitions)
    assert constants[0]["resolved"] is True
    assert constants[0]["value"] == 4


def test_a_constant_keeps_its_value_and_not_its_expression():
    extracted = {
        "Fixture": {
            "sources": [], "constructor": {}, "template": {},
            "members": {"instance": [], "prototype": [], "interface": [{
                "name": "COPY_SRC", "kind": "constant", "value": "1 << 2",
            }]},
            "constants": [{"name": "COPY_SRC", "expression": "1 << 2", "resolved": True, "value": 4}],
        },
    }
    compact = extract_idl.idl_interfaces(extracted)["Fixture"]
    assert compact["constants"] == [{"name": "COPY_SRC", "resolved": True, "value": 4, "location": "interface"}]


def test_idl_metadata_reads_star_exposure_and_callback_interfaces(tmp_path):
    (tmp_path / "streams.idl").write_text(
        "[\n    Exposed=*\n] interface ReadableStream {\n};\n", encoding="utf-8")
    (tmp_path / "node_filter.idl").write_text(
        "[\n    Exposed=Window\n] callback interface NodeFilter {\n};\n", encoding="utf-8")
    (tmp_path / "url.idl").write_text(
        "[\n    Exposed=Window,\n    LegacyWindowAlias=webkitURL\n] interface URL {\n};\n",
        encoding="utf-8")
    metadata = extract_idl._idl_metadata(tmp_path)
    assert metadata["ReadableStream"]["exposed_in"] == ["Window", "Worker"]
    assert metadata["NodeFilter"]["exposed_in"] == ["Window"]
    assert metadata["URL"]["aliases"] == ["webkitURL"]


def test_the_definition_kind_decides_the_interface_object():
    """One word, three kinds: a namespace has no prototype either, as ``CSS`` shows."""
    namespace = extract_idl.extract_template(
        "WrapperTypeInfo::kWrapperTypeNoPrototype,\nWrapperTypeInfo::kIdlNamespace,\n")
    callback = extract_idl.extract_template(
        "WrapperTypeInfo::kWrapperTypeNoPrototype,\nWrapperTypeInfo::kIdlInterface,\n")
    ordinary = extract_idl.extract_template("WrapperTypeInfo::kIdlInterface,\n")

    assert namespace["definition_kind"] == DefinitionKind.kIdlNamespace
    assert callback["definition_kind"] == DefinitionKind.kWrapperTypeNoPrototype
    #: An ordinary interface states nothing: the fragment of a split binding that carries no
    #: ``WrapperTypeInfo`` (``CSS`` is declared in one file and implemented in another) then
    #: cannot erase the kind the other fragment declares.
    assert ordinary["definition_kind"] is None


def test_template_handler_comments_are_not_callback_names():
    text = r'''
void NamedGetterCallback() {}
void NamedSetterCallback() {}
void NamedQueryCallback() {}
void NamedDeleterCallback() {}
void NamedEnumeratorCallback() {}
void NamedDefinerCallback() {}
void IndexedGetterCallback() {}
void IndexedSetterCallback() {}
void IndexedQueryCallback() {}
void IndexedDeleterCallback() {}
void IndexedEnumeratorCallback() {}
void IndexedDefinerCallback() {}
void Install() {
  NamedPropertyHandlerConfiguration(
      NamedGetterCallback,
      NamedSetterCallback,
      // query
      NamedQueryCallback,
      // deleter
      NamedDeleterCallback,
      // enumerator
      NamedEnumeratorCallback,
      // definer
      NamedDefinerCallback);
  IndexedPropertyHandlerConfiguration(
      IndexedGetterCallback, IndexedSetterCallback, /* query */ IndexedQueryCallback,
      IndexedDeleterCallback, IndexedEnumeratorCallback, IndexedDefinerCallback);
}
'''
    handlers = extract_template(text)["handlers"]
    assert handlers["named"] == {
        "get": "NamedGetterCallback", "set": "NamedSetterCallback",
        "query": "NamedQueryCallback", "del": "NamedDeleterCallback",
        "enum": "NamedEnumeratorCallback", "definer": "NamedDefinerCallback",
    }
    assert handlers["indexed"] == {
        "get": "IndexedGetterCallback", "set": "IndexedSetterCallback",
        "query": "IndexedQueryCallback", "del": "IndexedDeleterCallback",
        "enum": "IndexedEnumeratorCallback", "definer": "IndexedDefinerCallback",
    }


def test_cross_origin_configurations_are_not_the_interfaces_own_handlers():
    """Cross-origin setups build their own configurations, inside the access check.

    Reading those as the interface's own handlers is what gave a global named
    handlers its IDL never declares.
    """
    text = r'''
void Install(InstanceTemplate* instance_template) {
  v8::NamedPropertyHandlerConfiguration(
      V8Widget::NamedPropertyGetterCallback,
      V8Widget::NamedPropertySetterCallback,
      nullptr,
      nullptr,
      nullptr,
      nullptr,
      v8::Local<v8::Value>(),
      v8::PropertyHandlerFlags::kNone);
  instance_template->SetAccessCheckCallbackAndHandler(
      CrossOriginAccessCheckCallback,
      v8::NamedPropertyHandlerConfiguration(
          CrossOriginNamedGetterCallback,
          CrossOriginNamedSetterCallback,
          CrossOriginNamedQueryCallback,
          CrossOriginNamedDeleterCallback,
          CrossOriginNamedEnumeratorCallback,
          CrossOriginNamedDefinerCallback,
          v8::Local<v8::Value>(),
          v8::PropertyHandlerFlags::kNone),
      v8::IndexedPropertyHandlerConfiguration(
          CrossOriginIndexedGetterCallback,
          nullptr,
          nullptr,
          nullptr,
          nullptr,
          nullptr,
          v8::Local<v8::Value>(),
          v8::PropertyHandlerFlags::kNone));
}
'''
    handlers = extract_template(text)["handlers"]
    assert handlers["named"] == {
        "get": "V8Widget::NamedPropertyGetterCallback",
        "set": "V8Widget::NamedPropertySetterCallback",
    }
    assert handlers["indexed"] == {}
    assert handlers["cross_origin"]["named"] == {
        "get": "CrossOriginNamedGetterCallback", "set": "CrossOriginNamedSetterCallback",
        "query": "CrossOriginNamedQueryCallback", "del": "CrossOriginNamedDeleterCallback",
        "enum": "CrossOriginNamedEnumeratorCallback", "definer": "CrossOriginNamedDefinerCallback",
    }
    assert handlers["cross_origin"]["indexed"] == {"get": "CrossOriginIndexedGetterCallback"}


def test_a_named_handler_needs_a_named_getter_in_the_idl():
    """The IDL decides which families a set of generated handlers can belong to."""
    named = _idl_property_families("  [NotEnumerable, CrossOrigin] getter object (DOMString name);\n")
    indexed = _idl_property_families("  getter Widget (unsigned long index);\n")
    assert named == {"named": {"get": True}, "indexed": {}}
    assert indexed == {"named": {}, "indexed": {"get": True}}

    metadata = {"Window": {"properties": indexed}, "Storage": {"properties": named}}
    extracted = {
        "Window": {"template": {"handlers": {"named": {"get": "callback"}}}},
        "Storage": {"template": {"handlers": {"named": {"get": "callback"}}}},
    }
    assert _idl_handler_findings(extracted, metadata) == [{
        "interface": "Window",
        "family": "named",
        "handlers": ["get"],
        "reason": "no named getter or setter in the interface's IDL",
    }]


def test_the_document_states_the_chromium_release_it_was_read_from():
    """The release comes from the checkout, not from the GN output directory or the fetch target."""
    metadata = _bundled_baseline_document()["idl"]

    assert "renderer_snapshot" not in metadata
    assert extract_idl.VERSION_PATTERN.fullmatch(metadata["chromium_version"])


def test_the_chromium_version_is_read_from_the_checkout(tmp_path):
    version_file = tmp_path / "src" / "chrome" / "VERSION"
    version_file.parent.mkdir(parents=True)
    version_file.write_text("MAJOR=154\nMINOR=0\nBUILD=8030\nPATCH=0\n", encoding="ascii")

    assert extract_idl.read_chromium_version(tmp_path) == "154.0.8030.0"


def test_a_checkout_that_states_no_version_is_refused_by_name(tmp_path):
    with pytest.raises(ValueError, match="VERSION"):
        extract_idl.read_chromium_version(tmp_path)


def test_generated_baseline_keeps_full_runtime_snapshot_and_report():
    baseline = _bundled_baseline_document()
    metadata = baseline["idl"]
    assert metadata["version"] == extract_idl.IDL_VERSION
    assert metadata["report"]["interfaces"] > 1000
    assert metadata["report"]["unresolved_signatures"] > 0
    interfaces = baseline["interfaces"]
    assert all("callbacks" not in value for value in interfaces.values())
    assert len(interfaces["Event"]["members"]["prototype"]) >= 5
    assert len(interfaces["Node"]["members"]["prototype"]) > 10
    assert len(interfaces["URL"]["members"]["interface"]) >= 2
    assert interfaces["HTMLAllCollection"]["template"]["undetectable"] is True
    handlers = interfaces["WindowProperties"]["template"]["handlers"]
    assert handlers["named"]["del"] == 1
    assert handlers["named"]["definer"] == 1
    assert handlers["indexed"]["del"] == 1
    assert handlers["indexed"]["definer"] == 1
    entry = interfaces["URL"]
    assert set(entry) == {"aliases", "constants", "constructor", "exposed_in", "members", "parent", "tag", "template"}
    assert "provenance" not in entry
    assert "handlers" in entry["template"]
    assert all(member["kind"] != "constant" for values in entry["members"].values() for member in values)


def test_write_idl_writes_one_json_file(tmp_path):
    document = {"idl": {"version": 7}, "interfaces": {"Fixture": {"parent": None}}}
    written = write_idl(tmp_path / "idl.json", document)
    assert written.name == "idl.json"
    assert json.loads(written.read_text(encoding="utf-8")) == document


def test_a_document_states_only_what_a_binding_reads():
    extracted = {
        "Fixture": {
            "parent": None,
            "sources": [],
            "constructor": {"callback": "ConstructorCallback"},
            "template": {
                "call_handler": "CallHandler",
                "access_check": {"callback": "AccessCheck", "with_handler": True},
                "handlers": {"named": {"get": "NamedGetterCallback"}, "indexed": {},
                             "cross_origin": {"named": {}, "indexed": {}}},
            },
            "members": {"instance": [], "prototype": [{
                "name": "run", "kind": "operation", "callback": "RunCallback",
                "world": "AllWorlds", "length": 0, "signature": {"parameters": []},
            }, {
                "name": "value", "kind": "attribute", "getter": "GetCallback",
                "setter": "SetCallback", "world": "AllWorlds",
            }], "interface": []},
            "constants": [],
        },
    }
    compact = extract_idl.idl_interfaces(extracted)["Fixture"]
    assert "callback" not in compact["constructor"]
    assert compact["template"]["call_handler"] == 1
    assert compact["template"]["access_check"] == {"with_handler": True, "enabled": 1}
    assert compact["template"]["handlers"]["named"]["get"] == 1
    operation, attribute = compact["members"]["prototype"]
    # Only what the runtime reads survives: the world's name becomes the one bit it needs.
    assert "callback" not in operation and "signature" not in operation
    assert operation["main_world"] is True and "world" not in operation and "raw" not in operation
    assert "getter" not in attribute and "readonly" not in attribute and attribute["setter"] == 1
    assert "signature" not in compact["constructor"]


def test_a_member_of_another_world_states_its_bit_as_false():
    """A runtime baseline says which world a member belongs to, not the world's name."""
    extracted = {"Fixture": {"members": {"prototype": [
        {"name": "run", "kind": "operation", "world": "IsolatedWorld", "length": 0},
    ]}}}
    compact = extract_idl.idl_interfaces(extracted)["Fixture"]
    assert compact["members"]["prototype"][0]["main_world"] is False


def test_no_alloc_direct_call_tables_keep_their_operations():
    """Chromium emits the fast-path methods into a table of their own, whose entries carry
    one more brace level and a trailing ``v8::CFunction`` reference."""
    text = r'''
static const IDLMemberInstaller::NoAllocDirectCallOperationConfig kOperationTable[] = {
  {{"bindBuffer", BindBufferOperationCallback, 2, unsigned(v8::None), unsigned(IDLMemberInstaller::FlagLocation::kPrototype), unsigned(IDLMemberInstaller::FlagWorld::kAllWorlds), unsigned(IDLMemberInstaller::FlagReceiverCheck::kCheck), unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck), unsigned(v8::SideEffectType::kHasSideEffect)}, kNoAllocDirectCallOverloadsOfBindBuffer, std::size(kNoAllocDirectCallOverloadsOfBindBuffer)},
  {{"viewport", ViewportOperationCallback, 4, unsigned(v8::None), unsigned(IDLMemberInstaller::FlagLocation::kPrototype), unsigned(IDLMemberInstaller::FlagWorld::kAllWorlds), unsigned(IDLMemberInstaller::FlagReceiverCheck::kCheck), unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck), unsigned(v8::SideEffectType::kHasSideEffect)}, kNoAllocDirectCallOverloadsOfViewport, std::size(kNoAllocDirectCallOverloadsOfViewport)},
};
void BindBufferOperationCallback(const v8::FunctionCallbackInfo<v8::Value>& info) {
  if (UNLIKELY(info.Length() < 2)) { exception_state.ThrowTypeError(ExceptionMessages::NotEnoughArguments(2, info.Length())); }
  auto&& target = NativeValueTraits<IDLUnsignedLong>::ArgumentValue(isolate, 0, info[0], exception_state);
}
'''
    members = extract_idl.extract_members(text)
    assert [item["name"] for item in members["prototype"]] == ["bindBuffer", "viewport"]
    assert members["prototype"][0]["kind"] == "operation"
    assert members["prototype"][0]["length"] == 2
    assert members["prototype"][0]["location"] == "prototype"
    assert members["prototype"][0]["signature"]["required"] == 2
    assert members["prototype"][1]["length"] == 4


_SCHEMA_HEADER = r'''
namespace blink { class IDLMemberInstaller {
 public:
  struct AttributeConfig {
    AttributeConfig& operator=(const AttributeConfig&) = delete;
    const char* property_name;
    v8::FunctionCallback callback_for_get;
    v8::FunctionCallback callback_for_set;
    unsigned v8_property_attribute : 3;
    unsigned location : 2;
    unsigned world : 2;
    unsigned receiver_check : 1;
    unsigned cross_origin_check_for_get : 1;
    unsigned cross_origin_check_for_set : 1;
    unsigned v8_side_effect : 2;
    unsigned v8_cached_accessor : 2;
  };
  struct NoAllocDirectCallAttributeConfig {
    AttributeConfig attribute_config;
    raw_ptr<const v8::CFunction> v8_cfunction_for_set;
  };
  struct ConstantValueConfig {
    const char* name;
    int64_t value;
  };
  struct OperationConfig {
    OperationConfig& operator=(const OperationConfig&) = delete;
    const char* property_name;
    v8::FunctionCallback callback;
    unsigned length : 8;
    unsigned v8_property_attribute : 3;
    unsigned location : 2;
    unsigned world : 2;
    unsigned receiver_check : 1;
    unsigned cross_origin_check : 1;
    unsigned v8_side_effect : 2;
  };
  struct NoAllocDirectCallOperationConfig {
    OperationConfig operation_config;
    raw_ptr<const v8::CFunction> v8_cfunction_table_data;
    uint32_t v8_cfunction_table_size;
  };
  struct ExposedConstructConfig {
    ExposedConstructConfig& operator=(const ExposedConstructConfig&) = delete;
    const char* name;
    v8::AccessorNameGetterCallback callback;
  };
};
}
'''


def test_installer_schema_is_read_from_the_chromium_header(tmp_path):
    header = tmp_path / "idl_member_installer.h"
    header.write_text(_SCHEMA_HEADER, encoding="utf-8")
    schema = extract_idl.parse_installer_schema(header)
    assert [field.name for field in schema["AttributeConfig"]] == [
        "property_name", "callback_for_get", "callback_for_set", "v8_property_attribute",
        "location", "world", "receiver_check", "cross_origin_check_for_get",
        "cross_origin_check_for_set", "v8_side_effect", "v8_cached_accessor",
    ]
    assert schema["NoAllocDirectCallAttributeConfig"][0].nested == "AttributeConfig"
    assert schema["NoAllocDirectCallOperationConfig"][0].nested == "OperationConfig"
    bad = tmp_path / "bad.h"
    bad.write_text(_SCHEMA_HEADER.replace("    unsigned v8_cached_accessor : 2;\n", ""), encoding="utf-8")
    with pytest.raises(extract_idl.ExtractionError, match="AttributeConfig fields changed"):
        extract_idl.parse_installer_schema(bad)


def test_no_alloc_direct_call_attribute_table_restores_canvas_members():
    fields = (
        "globalAlpha", "imageSmoothingEnabled", "shadowOffsetX", "shadowOffsetY",
        "shadowBlur", "lineWidth", "miterLimit", "lineDashOffset",
    )
    entries = "\n".join(
        '{{"%s", GetCallback, SetCallback, unsigned(v8::None), '
        'unsigned(IDLMemberInstaller::FlagLocation::kPrototype), '
        'unsigned(IDLMemberInstaller::FlagWorld::kAllWorlds), '
        'unsigned(IDLMemberInstaller::FlagReceiverCheck::kCheck), '
        'unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck), '
        'unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kDoNotCheck), '
        'unsigned(v8::SideEffectType::kHasNoSideEffect), '
        'unsigned(V8PrivateProperty::CachedAccessor::kNone)}, k%sSetNoAllocDirectCall},'
        % (name, name) for name in fields)
    text = ("static const IDLMemberInstaller::NoAllocDirectCallAttributeConfig"
            " kAttributeTable[] = {\n" + entries + "\n};")
    members, constructs, counts = extract_idl.extract_tables(text)
    assert constructs == []
    assert counts == {"NoAllocDirectCallAttributeConfig": 1}
    assert [member["name"] for member in members["prototype"]] == list(fields)
    alpha = members["prototype"][0]
    assert alpha["kind"] == "attribute"
    assert alpha["side_effect"] == "HasNoSideEffect"
    assert alpha["cached_accessor"] == "None"
    assert alpha["cross_origin_get"] == "Check"
    assert alpha["cross_origin_set"] == "DoNotCheck"
    assert alpha["cross_origin"] == "Check"
    assert alpha["readonly"] is False


def test_exposed_construct_tables_are_captured_separately():
    text = ('static const IDLMemberInstaller::ExposedConstructConfig'
            ' kExposedConstructTable[] = {\n'
            '{"Widget", WidgetExposedConstructCallback},\n};')
    members, constructs, counts = extract_idl.extract_tables(text)
    assert members == {"instance": [], "prototype": [], "interface": []}
    assert constructs == ["Widget"]
    assert counts == {"ExposedConstructConfig": 1}


def test_unknown_generated_table_types_and_install_calls_fail_closed():
    with pytest.raises(extract_idl.ExtractionError, match="unsupported generated table type"):
        extract_idl.extract_members(
            "static const IDLMemberInstaller::FutureConfig kFutureTable[] = {{}};")
    with pytest.raises(extract_idl.ExtractionError, match="unknown IDLMemberInstaller call"):
        extract_idl.extract_members(
            "void f() { IDLMemberInstaller::InstallFutureProperties(nullptr); }")


def test_a_table_entry_with_the_wrong_field_count_fails_closed():
    text = r'''
static const IDLMemberInstaller::AttributeConfig kAttributeTable[] = {
  {"short", GetterCallback, nullptr, unsigned(v8::None),
   unsigned(IDLMemberInstaller::FlagLocation::kPrototype),
   unsigned(IDLMemberInstaller::FlagWorld::kAllWorlds),
   unsigned(IDLMemberInstaller::FlagReceiverCheck::kCheck),
   unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck),
   unsigned(IDLMemberInstaller::FlagCrossOriginCheck::kCheck),
   unsigned(v8::SideEffectType::kHasSideEffect)},
};
'''
    with pytest.raises(extract_idl.ExtractionError, match="expected 11"):
        extract_idl.extract_members(text)


def _manifest_for(definitions, *, synthetic=None, constructs=None):
    from pyv8c.tools.web_idl_manifest import WebIdlManifest
    by_name = {definition.name: definition for definition in definitions}
    return WebIdlManifest(
        definitions=by_name,
        known_definitions=frozenset(by_name),
        callback_interfaces=frozenset(),
        synthetic_iterators=dict(synthetic or {}),
        aliases=frozenset(),
        legacy_factories=frozenset(),
        construct_names=frozenset(by_name if constructs is None else constructs),
        counts={},
        database_path="web_idl_database.pickle",
        database_sha256="0" * 64,
    )


def _definition(name="Fixture", *, attributes=("value",), operations=("run",),
                constants=("ANSWER",), static_attribute=False):
    from pyv8c.tools.web_idl_manifest import DefinitionManifest, MemberSpec
    return DefinitionManifest(
        name=name, kind="interface", parent=None, exposed_in=("Window",),
        attributes=tuple(MemberSpec(item, "attribute", static_attribute) for item in attributes),
        operations=tuple(MemberSpec(item, "operation", False) for item in operations),
        constants=tuple(MemberSpec(item, "constant", False) for item in constants),
        constructors=0, legacy_factories=(), aliases=(), iterable=None,
        sync_iterator=None, async_iterator=None, stringifier=False,
    )


def _generated_definition(name="Fixture", *, attributes=(("value", False),),
                          operations=(("run", False),), constants=("ANSWER",)):
    members = {"instance": [], "prototype": [], "interface": []}
    for member_name, static in attributes:
        location = "interface" if static else "prototype"
        members[location].append({"name": member_name, "kind": "attribute", "location": location})
    for member_name, static in operations:
        location = "interface" if static else "prototype"
        members[location].append({"name": member_name, "kind": "operation", "location": location})
    return {"members": members, "constants": [{"name": item} for item in constants]}


def test_reconciliation_reports_missing_and_unexpected_members():
    manifest = _manifest_for([_definition()])
    result = {"Fixture": _generated_definition()}
    assert extract_idl._reconcile(result, {"Fixture"}, manifest)["passed"] is True

    missing = _generated_definition(attributes=())
    with pytest.raises(extract_idl.ReconciliationError, match="missing member Fixture.attribute 'value'"):
        extract_idl._reconcile({"Fixture": missing}, {"Fixture"}, manifest)

    extra = _generated_definition(operations=(("run", False), ("extra", False)))
    with pytest.raises(extract_idl.ReconciliationError, match="unexpected member Fixture.operation 'extra'"):
        extract_idl._reconcile({"Fixture": extra}, {"Fixture"}, manifest)

    wrong_static = _manifest_for([_definition(static_attribute=True)])
    with pytest.raises(extract_idl.ReconciliationError, match="Fixture.attribute 'value'"):
        extract_idl._reconcile({"Fixture": _generated_definition()}, {"Fixture"}, wrong_static)


def test_reconciliation_allows_only_manifest_declared_synthetic_iterators():
    manifest = _manifest_for([_definition()], synthetic={"SyncIterator_Fixture": "Fixture"})
    result = {"Fixture": _generated_definition(),
              "SyncIterator_Fixture": _generated_definition(constants=())}
    assert extract_idl._reconcile(result, {"Fixture"}, manifest)["passed"] is True

    result["UnexpectedInterface"] = _generated_definition(constants=())
    with pytest.raises(extract_idl.ReconciliationError, match="unexpected definition UnexpectedInterface"):
        extract_idl._reconcile(result, {"Fixture"}, manifest)


def test_reconciliation_requires_every_exposed_construct():
    manifest = _manifest_for([_definition()])
    with pytest.raises(extract_idl.ReconciliationError, match="missing ExposedConstruct Fixture"):
        extract_idl._reconcile({"Fixture": _generated_definition()}, set(), manifest)


CHROMIUM_158 = Path("/Users/ww/chromium-158")
CHROMIUM_158_DATABASE = (CHROMIUM_158 / "src" / "out" / "Idl158" / "gen" / "third_party"
                         / "blink" / "renderer" / "bindings" / "web_idl_database.pickle")
CHROMIUM_158_HEADER = (CHROMIUM_158 / "src" / "third_party" / "blink" / "renderer"
                       / "platform" / "bindings" / "idl_member_installer.h")
CANVAS_MIXIN_ATTRIBUTES = {
    "globalAlpha", "imageSmoothingEnabled", "shadowOffsetX", "shadowOffsetY",
    "shadowBlur", "lineWidth", "miterLimit", "lineDashOffset",
}


@pytest.mark.skipif(not CHROMIUM_158_DATABASE.is_file() or not CHROMIUM_158_HEADER.is_file(),
                    reason="Chromium 158 generated bindings and Web IDL Database are not available")
def test_real_chromium_158_bindings_reconcile_with_the_web_idl_database():
    from pyv8c.tools.web_idl_manifest import default_scripts_dir, load_web_idl_manifest
    header_sha = __import__("hashlib").sha256(CHROMIUM_158_HEADER.read_bytes()).hexdigest()
    manifest = load_web_idl_manifest(CHROMIUM_158_DATABASE, default_scripts_dir(CHROMIUM_158))
    schema = extract_idl.parse_installer_schema(CHROMIUM_158_HEADER)
    renderer = CHROMIUM_158_DATABASE.parent
    source_idl = CHROMIUM_158 / "src" / "third_party" / "blink" / "renderer"
    extracted = extract_idl.extract(
        renderer, source_idl, manifest=manifest, schema=schema,
        installer_schema_sha256=header_sha)
    report = extracted.pop("_report")
    assert report["reconciliation"]["passed"] is True
    assert report["reconciliation"]["synthetic_iterators"]
    for name, expected_count in (("CanvasRenderingContext2D", 29),
                                 ("OffscreenCanvasRenderingContext2D", 29),
                                 ("PaintRenderingContext2D", 17)):
        attributes = [member for member in extracted[name]["members"]["prototype"]
                      if member["kind"] == "attribute"]
        assert len(attributes) == expected_count
        assert CANVAS_MIXIN_ATTRIBUTES <= {member["name"] for member in attributes}
        alpha = next(member for member in attributes if member["name"] == "globalAlpha")
        assert alpha["side_effect"] == "HasNoSideEffect"
        assert alpha["cached_accessor"] == "None"
    href = next(member for member in extracted["Location"]["members"]["instance"]
                if member["name"] == "href")
    assert (href["cross_origin_get"], href["cross_origin_set"]) == ("Check", "DoNotCheck")


def test_the_158_baseline_carries_canvas_and_attribute_metadata_without_patching():
    import zipfile
    from pyv8c.engine import idl as idl_module
    archive = Path(extract_idl.__file__).resolve().parents[1] / "idl" / "idl-158.0.8127.36.zip"
    with zipfile.ZipFile(archive) as opened:
        document = json.loads(opened.read(opened.namelist()[0]))
    interfaces = document["interfaces"]
    for name, expected_count in (("CanvasRenderingContext2D", 29),
                                 ("OffscreenCanvasRenderingContext2D", 29),
                                 ("PaintRenderingContext2D", 17)):
        attributes = [member for member in interfaces[name]["members"]["prototype"]
                      if member["kind"] == "attribute"]
        assert len(attributes) == expected_count
        assert CANVAS_MIXIN_ATTRIBUTES <= {member["name"] for member in attributes}
        alpha = next(member for member in attributes if member["name"] == "globalAlpha")
        assert alpha["side_effect"] == "HasNoSideEffect"
        assert alpha["cached_accessor"] == "None"
    href = next(member for member in interfaces["Location"]["members"]["instance"]
                if member["name"] == "href")
    assert (href["cross_origin_get"], href["cross_origin_set"]) == ("Check", "DoNotCheck")
    provenance = document["idl"]["provenance"]
    assert provenance["reconciliation"]["passed"] is True
    assert provenance["web_idl_database"]["sha256"]
    # The regenerated document is already complete, so the legacy Canvas patch is a no-op.
    assert idl_module._supplement_interfaces(interfaces) is interfaces


def test_idl_member_keeps_separate_cross_origin_checks(tmp_path):
    document = {
        "idl": {"version": extract_idl.IDL_VERSION},
        "interfaces": {
            "Location": {"parent": None, "members": {"instance": [{
                "name": "href", "kind": "attribute", "setter": 1,
                "cross_origin": "Check", "cross_origin_get": "Check",
                "cross_origin_set": "DoNotCheck", "side_effect": "HasNoSideEffect",
            }]}},
            "Legacy": {"parent": None, "members": {"prototype": [{
                "name": "value", "kind": "attribute", "setter": 1,
                "cross_origin": "DoNotCheck",
            }]}},
        },
    }
    path = write_idl(tmp_path / "idl.json", document)
    idl = Idl.load(path, profile=None)
    href = idl.member("Location", "href", "attribute")
    assert (href.cross_origin_get, href.cross_origin_set) == ("Check", "DoNotCheck")
    legacy = idl.member("Legacy", "value", "attribute")
    assert (legacy.cross_origin_get, legacy.cross_origin_set) == ("DoNotCheck", "DoNotCheck")
