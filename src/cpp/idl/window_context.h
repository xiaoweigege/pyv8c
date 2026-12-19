#pragma once
#include "v8.h"
#include "binding_abi.h"

namespace window_plan {
struct BindingPlanView;
// One typed layout for V8 Context embedder data. Slot zero belongs to V8's debugger.
enum class ContextSlot : int {
  Debugger = 0,
  Document = 1,
  Policy,
  Fixed,
  Parent,
  Top,
  Frame,
  Children,
  WebSession,
  RealmId,
  FirstReceiver,
};
constexpr int ContextSlotIndex(ContextSlot slot) { return static_cast<int>(slot); }
constexpr int ReceiverSlot(idl_abi::Receiver receiver) {
  return ContextSlotIndex(ContextSlot::FirstReceiver) + static_cast<int>(receiver);
}
void ClearRealmObjects(const BindingPlanView& binding_plan, v8::Isolate*, v8::Local<v8::Context>);
struct WindowTemplates {
  v8::Local<v8::FunctionTemplate> event_target, window;
};
WindowTemplates MakeWindowTemplates(const BindingPlanView& binding_plan, v8::Isolate*);
void InstallAccessErrorHandler(v8::Isolate*);
void ConfigureWindowProxyTemplate(const BindingPlanView&, v8::Isolate*, v8::Local<v8::ObjectTemplate>);
v8::Local<v8::Context> CreateWindowContext(const BindingPlanView& binding_plan, v8::Isolate*, v8::MicrotaskQueue*, WindowTemplates,
                                    v8::Local<v8::Object> proxy);
}
