#include "idl/installer.h"
#include "runtime/v8_runtime.h"
#include "idl/policy.h"
#include "idl/window_context.h"
#include <vector>

namespace window_plan {
namespace {
// Hidden V8 data belongs to the defining Realm, never to the reader. In particular,
// replacing a global parent constructor must not change a child's inheritance.
enum LazyField { Index, Template, ParentTemplate, Parent, FieldCount };

}  // namespace

v8::Local<v8::FunctionTemplate> BindingInstaller::MakeTemplate(
    std::size_t i, v8::Local<v8::FunctionTemplate> parent) const {
  const auto& row = plan.interfaces[i];
  v8::Local<v8::FunctionTemplate> t;
  if (row.target == CallTarget::Policy) {
    t = v8::FunctionTemplate::New(isolate, MemberCall, v8::Integer::New(isolate, -1 - static_cast<int>(i)));
  } else {
    auto data = native.Data(static_cast<BindingOp>(row.constructor));
    t = v8::FunctionTemplate::New(isolate, native.dispatch(AdapterKind::Unused), data);
  }
  ConfigureConstructor(t, row);
  t->SetClassName(v8::String::NewFromUtf8(isolate, plan.strings.data() + row.name).ToLocalChecked());
  t->SetLength(row.length);
  t->InstanceTemplate()->SetInternalFieldCount(1);
  if (native.properties) native.properties(native, row.receiver, t->InstanceTemplate());
  if (row.phase == InstallPhase::Location) {
    auto instance = t->InstanceTemplate();
    auto locked = static_cast<v8::PropertyAttribute>(v8::ReadOnly | v8::DontEnum | v8::DontDelete);
    instance->SetImmutableProto();
    instance->SetIntrinsicDataProperty(v8::String::NewFromUtf8Literal(isolate, "valueOf"), v8::kObjProto_valueOf, locked);
    instance->Set(v8::Symbol::GetToPrimitive(isolate), v8::Undefined(isolate), locked);
  }
  if (!parent.IsEmpty()) t->Inherit(parent);
  InstallTemplateMembers(row, t);
  return t;
}

bool BindingInstaller::Materialize(v8::Local<v8::Context> context, const Interface& row,
                                   v8::Local<v8::FunctionTemplate> templ,
                                   v8::Local<v8::Function> parent, v8::Local<v8::Function>& ctor) const {
  return templ->GetFunction(context).ToLocal(&ctor) &&
         (parent.IsEmpty() || ctor->SetPrototype(context, parent).FromMaybe(false)) &&
         InstallPrototype(context, row, templ, ctor);
}

void BindingInstaller::ResolveConstructor(v8::Local<v8::Name>, const v8::PropertyCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  auto data = info.Data().As<v8::Object>();
  auto context = data->GetCreationContextChecked(isolate);
  v8::Context::Scope scope(context);
  const auto& view = static_cast<V8Runtime*>(isolate->GetData(0))->binding_plan();
  BindingInstaller installer(view, isolate);
  const auto index = data->GetInternalField(Index).As<v8::Int32>()->Value();
  const auto& row = view.interfaces[index];
  v8::Local<v8::FunctionTemplate> parent_template;
  v8::Local<v8::Function> parent, ctor;
  if (row.parent >= 0) {
    parent_template = data->GetInternalField(ParentTemplate).As<v8::FunctionTemplate>();
    parent = data->GetInternalField(Parent).As<v8::Function>();
  }
  try {
    auto templ = row.template_policy == TemplatePolicy::Deferred
        ? installer.MakeTemplate(index, parent_template)
        : data->GetInternalField(Template).As<v8::FunctionTemplate>();
    if (installer.Materialize(context, row, templ, parent, ctor)) {
      info.GetReturnValue().Set(ctor);
      return;
    }
  } catch (...) {
    // Never unwind a C++ exception through V8.
  }
  isolate->ThrowException(v8::Exception::Error(
      v8::String::NewFromUtf8Literal(isolate, "IDL constructor installation failed")));
}

bool BindingInstaller::InstallInterfaces(
    v8::Local<v8::Context> context, v8::Local<v8::FunctionTemplate> event_target,
    std::vector<v8::Global<v8::FunctionTemplate>>& cache) const {
  const auto interfaces = plan.interfaces;
  const auto members = plan.members;
  const auto object_types = plan.object_types;
  auto name = [&](const Interface& row) {
    return v8::String::NewFromUtf8(isolate, plan.strings.data() + row.name).ToLocalChecked();
  };
  auto publish = [&](const Interface& row, v8::Local<v8::Object> value) {
    return context->Global()->DefineOwnProperty(context, name(row), value,
        static_cast<v8::PropertyAttribute>(row.flags)).FromMaybe(false);
  };
  // Only leaf interfaces without native dependencies can defer template creation.
  std::vector<v8::Local<v8::FunctionTemplate>> templates(interfaces.size());
  // The session belongs to one Isolate and plan. Never retain a Realm's
  // EventTarget template or any template that captures native callback data.
  cache.resize(interfaces.size());
  templates[plan.Index(Anchor::EventTarget)] = event_target;
  for (std::size_t i = 0; i < templates.size(); ++i) {
    const auto& row = interfaces[i];
    if (row.phase == InstallPhase::Context) continue;
    if (row.phase == InstallPhase::Namespace) {
      auto object = v8::Object::New(isolate);
      if (!InstallObject(context, row, object, members.subspan(row.first, row.count),
                         {}, {}) || !publish(row, object)) return false;
      continue;
    }
    if (row.template_policy == TemplatePolicy::Deferred) continue;
    v8::Local<v8::FunctionTemplate> parent;
    if (row.parent >= 0) parent = templates[row.parent];
    const bool reusable = row.template_policy == TemplatePolicy::Session;
    if (reusable && !cache[i].IsEmpty()) {
      templates[i] = cache[i].Get(isolate);
      continue;
    }
    templates[i] = MakeTemplate(i, parent);
    if (reusable) cache[i].Reset(isolate, templates[i]);
  }
  // Store brands in the receiver Realm, independently of replaceable JS constructors.
  for (std::size_t i = 0; i < templates.size(); ++i) {
    auto receiver = interfaces[i].receiver;
    if (receiver != Receiver::Signature && receiver != Receiver::Window) {
      if (templates[i].IsEmpty()) return false;
      context->SetEmbedderDataV2(ReceiverSlot(receiver), templates[i]);
    }
  }

  auto metadata = v8::ObjectTemplate::New(isolate);
  metadata->SetInternalFieldCount(FieldCount);
  std::vector<v8::Local<v8::Function>> constructors(interfaces.size());
  const auto base = plan.Index(Anchor::EventTarget);
  if (!templates[base]->GetFunction(context).ToLocal(&constructors[base])) return false;
  for (std::size_t i = 0; i < templates.size(); ++i) {
    const auto& row = interfaces[i];
    if (row.phase == InstallPhase::Context || row.phase == InstallPhase::Namespace) continue;
    v8::Local<v8::Function> parent;
    if (row.parent >= 0) parent = constructors[row.parent];
    if (row.phase == InstallPhase::DeferredConstructor) {
      v8::Local<v8::Object> data;
      if (!metadata->NewInstance(context).ToLocal(&data)) return false;
      data->SetInternalField(LazyField::Index, v8::Integer::New(isolate, static_cast<int>(i)));
      if (!templates[i].IsEmpty()) data->SetInternalField(Template, templates[i]);
      if (row.parent >= 0) {
        data->SetInternalField(ParentTemplate, templates[row.parent]);
        data->SetInternalField(Parent, parent);
      }
      if (!context->Global()->SetLazyDataProperty(context, name(row), ResolveConstructor, data,
              static_cast<v8::PropertyAttribute>(row.flags)).FromMaybe(false)) return false;
      continue;
    }
    if (!Materialize(context, row, templates[i], parent, constructors[i]) ||
        !publish(row, constructors[i])) return false;
  }
  for (int index = 0; index < std::size(object_types); ++index)
    context->SetEmbedderDataV2(ReceiverSlot(idl_abi::Receiver::Count) + index, templates[object_types[index]]->InstanceTemplate());
  return true;
}
}  // namespace window_plan
