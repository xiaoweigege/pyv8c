#include "idl/window_context.h"
#include "idl/plan_view.h"
#include "idl/receiver.h"
#include "runtime/v8_runtime.h"
#include "agent_abi.h"
#include "web/bindings/conversions.h"
#include <string_view>

namespace window_plan {
namespace {
using namespace webv8;

WindowAccess Decision(v8::Local<v8::Context> caller, v8::Local<v8::Context> target,
                       WindowKey kind, v8::Local<v8::Name> key = {}) {
  auto isolate = v8::Isolate::GetCurrent();
  auto* host = static_cast<V8Runtime*>(isolate->GetData(0));
  const auto caller_id = host->RealmIdForContext(caller);
  const auto target_id = host->RealmIdForContext(target);
  if (!caller_id || !target_id) return WindowAccess::Deny;
  auto query = [&](std::string_view name) {
    WindowAccess result{};
    const auto status = pyv8c_agent_access(host->runtime(), caller_id, target_id,
        reinterpret_cast<const std::uint8_t*>(name.data()), name.size(), kind, &result);
    return status == 0 ? result : WindowAccess::Deny;
  };
  if (kind != WindowKey::Name) return query({});
  v8::String::Utf8Value bytes(isolate, key);
  if (!*bytes) return WindowAccess::Deny;
  return query(std::string_view(*bytes, bytes.length()));
}

bool Accessible(v8::Local<v8::Context> caller, v8::Local<v8::Object> object, v8::Local<v8::Value>) {
  v8::Local<v8::Context> target;
  return object->GetCreationContext(v8::Isolate::GetCurrent()).ToLocal(&target) &&
         Decision(caller, target, WindowKey::Check) == WindowAccess::SameOrigin;
}

WindowKey KeyKind(v8::Isolate* isolate, v8::Local<v8::Name> key) {
  if (!key->IsSymbol()) return WindowKey::Name;
  auto symbol = key.As<v8::Symbol>();
  if (symbol->StrictEquals(v8::Symbol::GetToStringTag(isolate))) return WindowKey::ToStringTag;
  if (symbol->StrictEquals(v8::Symbol::GetHasInstance(isolate))) return WindowKey::HasInstance;
  if (symbol->StrictEquals(v8::Symbol::GetIsConcatSpreadable(isolate))) return WindowKey::IsConcatSpreadable;
  return WindowKey::OtherSymbol;
}

v8::Intercepted CrossOriginRead(v8::Local<v8::Name> key,
    const v8::PropertyCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  v8::Local<v8::Context> target;
  if (!info.Holder()->GetCreationContext(isolate).ToLocal(&target)) return v8::Intercepted::kNo;
  const auto policy = Decision(isolate->GetCurrentContext(), target, KeyKind(isolate, key), key);
  auto result = info.GetReturnValue();
  switch (policy) {
    case WindowAccess::Window: result.Set(target->Global()); break;
    case WindowAccess::Parent: result.Set(target->GetEmbedderData(ContextSlotIndex(ContextSlot::Parent))); break;
    case WindowAccess::Top: result.Set(target->GetEmbedderData(ContextSlotIndex(ContextSlot::Top))); break;
    case WindowAccess::Length: result.Set(target->GetEmbedderData(ContextSlotIndex(ContextSlot::Children)).As<v8::Array>()->Length()); break;
    case WindowAccess::Closed: result.Set(target->GetEmbedderData(ContextSlotIndex(ContextSlot::Parent))->IsNull()); break;
    case WindowAccess::Null: result.SetNull(); break;
    case WindowAccess::Undefined: result.SetUndefined(); break;
    default: Error(isolate, "Blocked cross-origin Window access", "SecurityError"); break;
  }
  return v8::Intercepted::kYes;
}

template <bool CrossOrigin>
v8::Intercepted ChildAt(std::uint32_t index, const v8::PropertyCallbackInfo<v8::Value>& info) {
  v8::Local<v8::Context> context;
  if (!info.Holder()->GetCreationContext(info.GetIsolate()).ToLocal(&context) ||
      context->GetNumberOfEmbedderDataFields() <= ContextSlotIndex(ContextSlot::Children)) return v8::Intercepted::kNo;
  auto isolate = info.GetIsolate();
  auto children = context->GetEmbedderData(ContextSlotIndex(ContextSlot::Children)).As<v8::Array>();
  if constexpr (CrossOrigin) {
    if (Decision(isolate->GetCurrentContext(), context, WindowKey::Index) != WindowAccess::Child || index >= children->Length()) {
      Error(isolate, "Blocked cross-origin Window index access", "SecurityError");
      return v8::Intercepted::kYes;
    }
  } else if (index >= children->Length()) {
    return v8::Intercepted::kNo;
  }
  v8::Local<v8::Value> child;
  if (children->Get(context, index).ToLocal(&child)) info.GetReturnValue().Set(child);
  return v8::Intercepted::kYes;
}

void ReadGlobal(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  auto context = ResolveReceiver(info, Receiver::Window);
  if (context.IsEmpty()) return;
  auto* host = static_cast<V8Runtime*>(isolate->GetData(0));
  const auto& row = host->binding_plan().globals[info.Data().As<v8::Int32>()->Value()];
  switch (row.key) {
    case GlobalKey::Window: case GlobalKey::Self: case GlobalKey::Frames:
      info.GetReturnValue().Set(context->Global()); return;
    case GlobalKey::Parent: info.GetReturnValue().Set(context->GetEmbedderData(ContextSlotIndex(ContextSlot::Parent))); return;
    case GlobalKey::Top: info.GetReturnValue().Set(context->GetEmbedderData(ContextSlotIndex(ContextSlot::Top))); return;
    case GlobalKey::FrameElement: info.GetReturnValue().Set(context->GetEmbedderData(ContextSlotIndex(ContextSlot::Frame))); return;
    case GlobalKey::Length: info.GetReturnValue().Set(context->GetEmbedderData(ContextSlotIndex(ContextSlot::Children)).As<v8::Array>()->Length()); return;
    case GlobalKey::Closed: info.GetReturnValue().Set(context->GetEmbedderData(ContextSlotIndex(ContextSlot::Parent))->IsNull()); return;
    case GlobalKey::Opener: info.GetReturnValue().SetNull(); return;
    case GlobalKey::Document: info.GetReturnValue().Set(context->GetEmbedderData(ContextSlotIndex(ContextSlot::Document))); return;
    default: Error(isolate, "Window global accessor is not implemented"); return;
  }
}

void ReplaceGlobal(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto context = ResolveReceiver(info, Receiver::Window);
  if (context.IsEmpty()) return;
  if (info.This()->DefineOwnProperty(context, info.Data().As<v8::String>(), info[0]).IsNothing()) return;
}

v8::Local<v8::FunctionTemplate> Accessor(v8::Isolate* isolate, bool setter,
    v8::Local<v8::String> key, std::size_t index) {
  v8::Local<v8::Value> data;
  if (setter) data = key;
  else data = v8::Integer::NewFromUnsigned(isolate, static_cast<std::uint32_t>(index));
  auto callback = setter ? ReplaceGlobal : ReadGlobal;
  auto fn = v8::FunctionTemplate::New(isolate, callback, data, {}, setter ? 1 : 0,
                                      v8::ConstructorBehavior::kThrow);
  fn->SetClassName(v8::String::Concat(isolate, String(isolate, setter ? "set " : "get "), key));
  return fn;
}
}  // namespace

void InstallAccessErrorHandler(v8::Isolate* isolate) {
  isolate->SetFailedAccessCheckCallbackFunction([](v8::Local<v8::Object>, v8::AccessType, v8::Local<v8::Value>) {
    webv8::Error(v8::Isolate::GetCurrent(), "Blocked cross-origin Window access", "SecurityError");
  });
}

void ConfigureWindowProxyTemplate(const BindingPlanView& plan, v8::Isolate* isolate,
                                 v8::Local<v8::ObjectTemplate> global) {
  global->SetImmutableProto();
  global->SetHandler(v8::IndexedPropertyHandlerConfiguration(ChildAt<false>));
  global->SetAccessCheckCallbackAndHandler(Accessible,
      v8::NamedPropertyHandlerConfiguration(CrossOriginRead), v8::IndexedPropertyHandlerConfiguration(ChildAt<true>));
  for (std::size_t i = 0; i < plan.globals.size(); ++i) {
    const auto& row = plan.globals[i];
    auto key = String(isolate, plan.strings.data() + row.name);
    auto getter = Accessor(isolate, false, key, i);
    auto setter = row.setter ? Accessor(isolate, true, key, i) : v8::Local<v8::FunctionTemplate>();
    global->SetAccessorProperty(key, getter, setter, static_cast<v8::PropertyAttribute>(row.flags));
  }
}
}  // namespace window_plan
