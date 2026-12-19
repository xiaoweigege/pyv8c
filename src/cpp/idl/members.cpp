#include "idl/installer.h"
#include <algorithm>
#include <string_view>
#include <vector>
#include "idl/receiver.h"
#include "runtime/v8_runtime.h"
#include "idl/policy.h"
#include "web/bindings/conversions.h"
#include "idl/window_context.h"
#include "web/bindings/adapters.h"
#include <stdexcept>

namespace window_plan {
using namespace webv8;
using Info = v8::FunctionCallbackInfo<v8::Value>;

v8::Local<v8::Value> NativeAdapter::Data(BindingOp op) const {
  if (!dispatch || !bind || !session) throw std::logic_error("missing native IDL adapter");
  return bind(session, op);
}

void BindingInstaller::ConfigureConstructor(v8::Local<v8::FunctionTemplate> constructor,
                                            const Interface& type) const {
  // 0 is a normal interface object; 1 is a callback interface with no "prototype".
  if (type.shape == 1) {
    constructor->RemovePrototype();
    return;
  }
  if (type.shape != 0) throw std::invalid_argument("invalid IDL constructor shape");
  if (type.prototype_flags == 7) constructor->ReadOnlyPrototype();
  else if (type.prototype_flags != 6) throw std::invalid_argument("invalid constructor prototype flags");
}
namespace {

void ReadReference(const Info& info) {
  auto isolate = info.GetIsolate();
  const auto& member = CallbackMember(info);
  auto context = ResolveReceiver(info, member.receiver);
  if (context.IsEmpty()) return;
  v8::Context::Scope scope(context);
  if (member.target == CallTarget::DocumentReference &&
      info.This() != context->GetEmbedderData(ContextSlotIndex(ContextSlot::Document))) return info.GetReturnValue().SetNull();
  const int slot = ReceiverSlot(idl_abi::Receiver::Count) + member.value;
  auto cached = context->GetEmbedderDataV2(slot);
  if (cached->IsObjectTemplate()) {
    v8::Local<v8::Object> instance;
    if (!cached.As<v8::ObjectTemplate>()->NewInstance(context).ToLocal(&instance)) return;
    context->SetEmbedderDataV2(slot, instance);
    info.GetReturnValue().Set(instance);
  } else if (cached->IsValue() && cached.As<v8::Value>()->IsObject()) {
    info.GetReturnValue().Set(cached.As<v8::Value>());
  } else {
    Error(isolate, "Realm object unavailable", "InvalidStateError");
  }
}

void ReplaceReference(const Info& info) {
  auto isolate = info.GetIsolate();
  const auto& member = CallbackMember(info);
  auto context = ResolveReceiver(info, member.receiver);
  if (context.IsEmpty()) return;
  v8::Context::Scope scope(context);
  auto& binding_plan = static_cast<V8Runtime*>(isolate->GetData(0))->binding_plan();
  auto key = String(isolate, binding_plan.strings.data() + member.name);
  if (info.This()->DefineOwnProperty(context, key, info[0]).IsNothing()) return;
}
}  // namespace


v8::Local<v8::FunctionTemplate> BindingInstaller::MemberTemplate(
    v8::Local<v8::FunctionTemplate> owner,
    const Member& row,
    v8::Local<v8::Name> key, Access access) const {
  const bool setter = access == Access::Set;
  const auto target = setter ? row.set_target : row.target;
  const auto code = setter ? row.setter : row.callback;
  v8::Local<v8::Value> data;
  v8::FunctionCallback handler;
  const int id = static_cast<int>(2 * (&row - plan.members.data()) + setter);
  data = v8::Integer::New(isolate, id);
  switch (target) {
    case CallTarget::Reference:
    case CallTarget::DocumentReference: handler = ReadReference; break;
    case CallTarget::ReplaceReference: handler = ReplaceReference; break;
    case CallTarget::Native:
      if (native.policy && native.policy->entries.contains(id)) {
        handler = MemberCall;
        break;
      }
      switch (row.adapter) {
        case AdapterKind::Event: handler = EventBinding; break;
        case AdapterKind::Timer: handler = TimerBinding; break;
        case AdapterKind::Performance: handler = PerformanceBinding; break;
        case AdapterKind::Resource: handler = ResourceBinding; break;
        case AdapterKind::Unused: throw std::logic_error("missing native member adapter");
        default:
          data = native.Data(static_cast<BindingOp>(code));
          handler = native.dispatch(row.adapter);
          data.As<v8::Object>()->SetInternalField(2, v8::Integer::New(isolate, static_cast<int>(row.receiver)));
          break;
      }
      break;
    case CallTarget::LockedStub:
    case CallTarget::Policy:
    case CallTarget::PromisePolicy:
      handler = target == CallTarget::PromisePolicy ? PromiseCall : MemberCall;
      break;
    default: throw std::logic_error("invalid IDL callback target");
  }
  v8::Local<v8::Signature> signature;
  if (row.receiver == Receiver::Signature) signature = v8::Signature::New(isolate, owner);
  const int length = access == Access::Method ? static_cast<int>(row.value) : setter;
  auto fn = v8::FunctionTemplate::New(isolate, handler, data, signature, length,
                                      v8::ConstructorBehavior::kThrow);
  const char* prefix = access == Access::Method ? "" : setter ? "set " : "get ";
  fn->SetClassName(v8::String::Concat(isolate, String(isolate, prefix), key.As<v8::String>()));
  return fn;
}

void BindingInstaller::InstallTemplateMembers(const Interface& type,
                                              v8::Local<v8::FunctionTemplate> owner) const {
  auto install = [&](const Member& row) {
    auto key = String(isolate, plan.strings.data() + row.name);
    auto flags = static_cast<v8::PropertyAttribute>(row.flags);
    auto make = [&](Access access) { return MemberTemplate(owner, row, key, access); };
    if (row.kind == Kind::Constant) {
      auto destination = row.destination == Destination::Instance
          ? v8::Local<v8::Template>(owner->InstanceTemplate())
          : v8::Local<v8::Template>(owner);
      destination->Set(key, v8::Integer::NewFromUnsigned(isolate, row.value), flags);
    } else if (row.kind == Kind::Operation) {
      auto destination = row.destination == Destination::Instance
          ? v8::Local<v8::Template>(owner->InstanceTemplate())
          : v8::Local<v8::Template>(owner);
      destination->Set(key, make(Access::Method), flags);
    } else {
      v8::Local<v8::FunctionTemplate> setter;
      if (row.set_target != CallTarget::Absent) setter = make(Access::Set);
      auto destination = row.destination == Destination::Instance
          ? v8::Local<v8::Template>(owner->InstanceTemplate())
          : v8::Local<v8::Template>(owner);
      destination->SetAccessorProperty(key, make(Access::Get), setter, flags);
    }
  };

  // V8 FunctionTemplate::Inherit links prototype templates, not the own
  // instance properties described by Web IDL. Carry inherited instance rows
  // root-first while letting the most-derived declaration shadow its bases.
  std::vector<const Interface*> ancestry;
  for (auto parent = type.parent; parent >= 0; parent = plan.interfaces[parent].parent)
    ancestry.push_back(&plan.interfaces[parent]);
  std::vector<std::vector<const Member*>> inherited(ancestry.size());
  std::vector<std::string_view> declared;
  auto own = plan.template_rows.subspan(type.template_first, type.template_count);
  for (auto index : own) {
    const auto& row = plan.members[type.first + index];
    if (row.destination == Destination::Instance)
      declared.emplace_back(plan.strings.data() + row.name);
  }
  for (std::size_t i = 0; i < ancestry.size(); ++i) {
    const auto& base = *ancestry[i];
    auto rows = plan.template_rows.subspan(base.template_first, base.template_count);
    for (auto index : rows) {
      const auto& row = plan.members[base.first + index];
      if (row.destination != Destination::Instance) continue;
      const std::string_view name(plan.strings.data() + row.name);
      if (std::find(declared.begin(), declared.end(), name) != declared.end()) continue;
      declared.push_back(name);
      inherited[i].push_back(&row);
    }
  }
  for (auto group = inherited.rbegin(); group != inherited.rend(); ++group)
    for (const auto* row : *group) install(*row);
  for (auto index : own) install(plan.members[type.first + index]);
}

bool BindingInstaller::InstallPrototype(v8::Local<v8::Context> context,
                                        const Interface& type,
                                        v8::Local<v8::FunctionTemplate> owner,
                                        v8::Local<v8::Function> constructor) const {
  if (type.shape == 1) return true;
  v8::Local<v8::Value> prototype_value;
  if (!constructor->Get(context, String(isolate, "prototype")).ToLocal(&prototype_value) ||
      !prototype_value->IsObject()) return false;
  auto prototype = prototype_value.As<v8::Object>();
  // V8 inserts a default constructor property when it materializes a FunctionTemplate. Remove
  // it first; the ordered IDL plan below will recreate it at Chrome's exact own-key position.
  if (!prototype->Delete(context, String(isolate, "constructor")).FromMaybe(false)) return false;
  return InstallObject(context, type, prototype,
      plan.members.subspan(type.first + type.prototype_start, type.prototype_count),
      owner, constructor);
}

bool BindingInstaller::InstallObject(v8::Local<v8::Context> context,
                                     const Interface& type, v8::Local<v8::Object> object,
                                     std::span<const Member> rows, v8::Local<v8::FunctionTemplate> owner,
                                     v8::Local<v8::Function> constructor) const {
  auto function = [&](const Member& row, v8::Local<v8::Name> key, Access access) {
    auto templ = MemberTemplate(owner, row, key, access);
    v8::Local<v8::Function> result;
    if (!templ->GetFunction(context).ToLocal(&result)) return v8::Local<v8::Function>();
    return result;
  };
  v8::Local<v8::Object> array_prototype;
  for (const auto& row : rows) {
    auto key_name = plan.strings.data() + row.name;
    v8::Local<v8::Name> key = String(isolate, key_name);
    if (row.kind == Kind::Iterator || row.kind == Kind::AsyncIterator)
      key = row.kind == Kind::Iterator ? v8::Symbol::GetIterator(isolate)
                                       : v8::Symbol::GetAsyncIterator(isolate);
    const auto flags = static_cast<v8::PropertyAttribute>(row.flags);
    if (row.kind == Kind::Constant) {
      if (!object->DefineOwnProperty(context, key, v8::Integer::NewFromUnsigned(isolate, row.value),
                                        flags).FromMaybe(false)) return false;
    } else if (row.kind == Kind::ConstructorSlot) {
      if (!object->DefineOwnProperty(context, key, constructor, flags).FromMaybe(false)) return false;
    } else if (row.kind == Kind::ToStringTag) {
      if (!object->DefineOwnProperty(context, v8::Symbol::GetToStringTag(isolate),
                                        String(isolate, plan.strings.data() + type.name), flags)
               .FromMaybe(false)) return false;
    } else if (row.kind == Kind::Unscopables) {
      auto names = v8::Object::New(isolate, v8::Null(isolate), nullptr, nullptr, 0);
      std::vector<std::string_view> keys;
      for (const auto& candidate : rows)
        if (candidate.unscopable) keys.emplace_back(plan.strings.data() + candidate.name);
      std::ranges::sort(keys);
      for (auto name : keys)
        if (!names->CreateDataProperty(context, String(isolate, name.data()),
                                       v8::True(isolate)).FromMaybe(false)) return false;
      if (!object->DefineOwnProperty(context, v8::Symbol::GetUnscopables(isolate), names, flags).FromMaybe(false)) return false;
    } else if (row.target == CallTarget::ArrayIntrinsic) {
      if (array_prototype.IsEmpty())
        array_prototype = v8::Array::New(isolate)->GetPrototype().As<v8::Object>();
      auto method = row.kind == Kind::Iterator ? plan.strings.data() + row.value : key_name;
      v8::Local<v8::Value> value;
      if (!array_prototype->Get(context, String(isolate, method)).ToLocal(&value) ||
          !value->IsFunction() ||
          !object->DefineOwnProperty(context, key, value, flags).FromMaybe(false)) return false;
    } else if (row.target == CallTarget::Alias) {
      // All string keys precede symbols. Capture the function once as a data property.
      v8::Local<v8::Value> value;
      if (!object->Get(context, String(isolate, plan.strings.data() + row.value)).ToLocal(&value) ||
          !value->IsFunction() ||
          !object->DefineOwnProperty(context, key, value, flags).FromMaybe(false)) return false;
    } else if (row.kind == Kind::Operation) {
      auto value = function(row, key, Access::Method);
      if (value.IsEmpty()) return false;
      if (!object->DefineOwnProperty(context, key, value, flags).FromMaybe(false)) return false;
    } else if (row.kind == Kind::Attribute) {
      auto getter = function(row, key, Access::Get);
      if (getter.IsEmpty()) return false;
      v8::Local<v8::Function> setter;
      if (row.set_target != CallTarget::Absent) {
        setter = function(row, key, Access::Set);
        if (setter.IsEmpty()) return false;
      }
      v8::PropertyDescriptor descriptor(getter, setter);
      descriptor.set_enumerable((flags & v8::DontEnum) == 0);
      descriptor.set_configurable((flags & v8::DontDelete) == 0);
      if (!object->DefineProperty(context, key, descriptor).FromMaybe(false)) return false;
    }
  }
  return true;
}

}  // namespace window_plan
