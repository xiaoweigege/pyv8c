#pragma once
#include <cstdint>
#include <map>
#include "binding_abi.h"
#include "web/bindings/callback.h"

class WebSession;

class ObserverRegistry final {
 public:
  explicit ObserverRegistry(WebSession& session) : session_(session) {}
  ObserverRegistry(const ObserverRegistry&) = delete;
  ObserverRegistry& operator=(const ObserverRegistry&) = delete;
  void Release(std::uint64_t id) { observers_.erase(id); }
  bool Queue(std::uint64_t realm);
  void Invoke(BindingOp, const v8::FunctionCallbackInfo<v8::Value>&);

 private:
  friend struct WebSessionTestAccess;
  WebSession& session_;
  // Only observing objects are rooted. The JS object owns its callback.
  struct Observer {
    std::uint64_t callback_realm;
    v8::Global<v8::Object> object;
    webv8::CallbackSlot<v8::Function> callback;
  };
  std::map<std::uint64_t, Observer> observers_;
  v8::Local<v8::Array> Records(std::uint64_t);
  static void Deliver(const v8::FunctionCallbackInfo<v8::Value>&);
};
