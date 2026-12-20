#include "idl/receiver.h"
#include "idl/window_context.h"
#include "web/bindings/conversions.h"
#include "runtime/v8_runtime.h"

namespace window_plan {
const Member& CallbackMember(const ReceiverCall& info) {
  auto* host = static_cast<V8Runtime*>(info.GetIsolate()->GetData(0));
  return host->binding_plan().members[info.Data().As<v8::Int32>()->Value() / 2];
}
BindingOp CallbackOperation(const ReceiverCall& info, const Member& member) {
  const bool setter = info.Data().As<v8::Int32>()->Value() % 2;
  return static_cast<BindingOp>(setter ? member.setter : member.callback);
}

v8::Local<v8::Context> ResolveReceiver(const ReceiverCall& info, Receiver expected) {
  auto isolate = info.GetIsolate();
  auto caller = isolate->GetCurrentContext();
  // Static members have no receiver. V8 itself checks signature-only members.
  if (expected == Receiver::Static || expected == Receiver::Signature) return caller;
  auto object = info.This();
  v8::Local<v8::Context> context;
  if (object->GetCreationContext(isolate).ToLocal(&context) &&
      context->GetNumberOfEmbedderDataFields() > ContextSlotIndex(ContextSlot::WebSession)) {
    const bool global = object == context->Global();
    bool valid = global && (expected == Receiver::Window || expected == Receiver::EventTarget);
    if (!global && expected != Receiver::Window && !object->IsProxy()) {
      const int slot = ReceiverSlot(expected);
      if (context->GetNumberOfEmbedderDataFields() > slot) {
        auto shape = context->GetEmbedderDataV2(slot);
        valid = shape->IsFunctionTemplate() && shape.As<v8::FunctionTemplate>()->HasInstance(object);
      }
    }
    if (valid) {
      if (caller->GetSecurityToken()->StrictEquals(context->GetSecurityToken())) return context;
      webv8::Error(isolate, "Blocked cross-origin access", "SecurityError");
      return {};
    }
  }
  webv8::Error(isolate, "Illegal invocation");
  return {};
}
}
