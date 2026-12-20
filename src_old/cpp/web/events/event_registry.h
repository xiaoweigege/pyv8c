#pragma once
#include <cstdint>
#include <map>
#include "event_abi.h"
#include "binding_abi.h"
#include "v8.h"
#include "web/bindings/callback.h"

class WebSession;

class EventRegistry final {
 public:
  explicit EventRegistry(WebSession& session) : session_(session) {}
  EventRegistry(const EventRegistry&) = delete;
  EventRegistry& operator=(const EventRegistry&) = delete;
  void RunEvent(v8::Local<v8::Context>, const ListenerInput&, v8::Local<v8::Object>, v8::Local<v8::Object>);
  void BindListener(const v8::FunctionCallbackInfo<v8::Value>&, BindingOp);
  void DispatchEvent(v8::Local<v8::Context>, std::uint64_t node, const char* type);
  void ReleaseRetired();
  void Detach(std::uint64_t realm);
  void Close();
  bool ResolveTarget(ListenerInput&, v8::Local<v8::Object>);
  void Bind(const v8::FunctionCallbackInfo<v8::Value>&, ListenerInput&, bool read);
  v8::Local<v8::Function> Resolve(const EventCall&, v8::Local<v8::Object>);

 private:
  friend struct WebSessionTestAccess;
  friend class DocumentEngine;
  WebSession& session_;
  struct EventObject {
    EventRegistry* registry;
    std::uint64_t id, realm;
    v8::Global<v8::Object> target;
  };
  struct Callback {
    std::uint64_t identity;
    webv8::CallbackSlot<v8::Function> function;
    v8::Global<v8::Private> anchor;
  };
  std::map<std::uint64_t, EventObject> event_objects_;
  std::map<std::uint64_t, Callback> callbacks_;
  std::uint64_t next_identity_ = 0;
  static void CollectEventObject(const v8::WeakCallbackInfo<EventObject>&);
};
