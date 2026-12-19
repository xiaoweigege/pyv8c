#include "idl/receiver.h"
#include "idl/window_context.h"
#include "idl/installer.h"
#include "web/bindings/conversions.h"

namespace window_plan {
namespace {
using namespace webv8;
using Info = v8::FunctionCallbackInfo<v8::Value>;

void Constructor(const Info& info) {
  if (!info.IsConstructCall()) Error(info.GetIsolate(), "Illegal constructor");
}
void Illegal(const Info& info) { Error(info.GetIsolate(), "Illegal constructor"); }

v8::Local<v8::FunctionTemplate> Make(const BindingPlanView& binding_plan, v8::Isolate* isolate, Anchor slot,
                                    v8::Local<v8::FunctionTemplate> parent = {}) {
  auto row = binding_plan.interfaces[binding_plan.Index(slot)];
  auto t = v8::FunctionTemplate::New(isolate, slot == Anchor::EventTarget ? Constructor : Illegal);
  BindingInstaller installer(binding_plan, isolate);
  installer.ConfigureConstructor(t, row);
  auto name = String(isolate, binding_plan.strings.data() + row.name);
  t->SetClassName(name);
  t->SetLength(row.length);
  if (!parent.IsEmpty()) t->Inherit(parent);
  auto proto = t->PrototypeTemplate();
  proto->SetImmutableProto();
  if (slot == Anchor::WindowProperties)
    proto->Set(v8::Symbol::GetToStringTag(isolate), name,
               static_cast<v8::PropertyAttribute>(v8::ReadOnly | v8::DontEnum));
  installer.InstallTemplateMembers(row, t);
  return t;
}
}  // namespace

void ClearRealmObjects(const BindingPlanView& binding_plan, v8::Isolate* isolate, v8::Local<v8::Context> context) {
  auto empty = v8::Undefined(isolate);
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Policy), empty);
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Fixed), empty);
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::WebSession), empty);
  for (int index = 0; index < std::size(binding_plan.object_types); ++index)
    context->SetEmbedderDataV2(ReceiverSlot(idl_abi::Receiver::Count) + index, empty);
}

WindowTemplates MakeWindowTemplates(const BindingPlanView& binding_plan, v8::Isolate* isolate) {
  auto event_target = Make(binding_plan, isolate, Anchor::EventTarget);
  auto properties = Make(binding_plan, isolate, Anchor::WindowProperties, event_target);
  auto window = Make(binding_plan, isolate, Anchor::Window, properties);
  ConfigureWindowProxyTemplate(binding_plan, isolate, window->InstanceTemplate());
  return {event_target, window};
}

v8::Local<v8::Context> CreateWindowContext(const BindingPlanView& binding_plan, v8::Isolate* isolate, v8::MicrotaskQueue* queue,
                                    WindowTemplates templates, v8::Local<v8::Object> proxy) {
  auto [event_target, window] = templates;
  auto context = v8::Context::New(isolate, nullptr, window->InstanceTemplate(), proxy, {}, queue);
  if (context.IsEmpty()) return {};
  v8::Context::Scope scope(context);
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Document), v8::Undefined(isolate));
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Parent), context->Global());
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Top), context->Global());
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Frame), v8::Null(isolate));
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Children), v8::Array::New(isolate));
  ClearRealmObjects(binding_plan, isolate, context);
  v8::Local<v8::Function> base, ctor;
  if (!event_target->GetFunction(context).ToLocal(&base) ||
      !window->GetFunction(context).ToLocal(&ctor) ||
      !ctor->SetPrototype(context, base).FromMaybe(false)) return {};
  BindingInstaller installer(binding_plan, isolate);
  if (!installer.InstallPrototype(context,
        binding_plan.interfaces[binding_plan.Index(Anchor::EventTarget)], event_target, base) ||
      !installer.InstallPrototype(context,
        binding_plan.interfaces[binding_plan.Index(Anchor::Window)], window, ctor)) return {};
  v8::Local<v8::Value> window_prototype;
  if (!ctor->Get(context, String(isolate, "prototype")).ToLocal(&window_prototype) ||
      !window_prototype->IsObject()) return {};
  // WindowProperties is a named-properties object without an own constructor.
  auto proto = window_prototype.As<v8::Object>();
  if (!proto->GetPrototype().As<v8::Object>()->Delete(context, String(isolate, "constructor")).FromMaybe(false))
    return {};
  auto publish = [&](Anchor slot, v8::Local<v8::Function> fn) {
    auto row = binding_plan.interfaces[binding_plan.Index(slot)];
    return context->Global()->DefineOwnProperty(context, String(isolate, binding_plan.strings.data() + row.name),
        fn, static_cast<v8::PropertyAttribute>(row.flags)).FromMaybe(false);
  };
  if (!publish(Anchor::EventTarget, base) || !publish(Anchor::Window, ctor)) return {};
  return context;
}
}  // namespace window_plan
