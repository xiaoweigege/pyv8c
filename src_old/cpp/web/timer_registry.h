#pragma once
#include <cstdint>
#include <map>
#include <vector>
#include "binding_abi.h"
#include "v8.h"
#include "web/bindings/callback.h"

class WebSession;

class TimerRegistry final {
 public:
  explicit TimerRegistry(WebSession& session) : session_(session) {}
  TimerRegistry(const TimerRegistry&) = delete;
  TimerRegistry& operator=(const TimerRegistry&) = delete;
  void Detach(std::uint64_t realm);
  void Close();
  template<auto invoke>
  static void Call(const v8::FunctionCallbackInfo<v8::Value>&);
  void Bind(const v8::FunctionCallbackInfo<v8::Value>&, BindingOp);
  void ReadClock(const v8::FunctionCallbackInfo<v8::Value>& info, BindingOp);
  void PostDue(std::uint64_t realm, std::uint32_t timer);

 private:
  friend struct WebSessionTestAccess;
  WebSession& session_;
  struct TimerHandles {
    std::uint64_t realm;
    webv8::CallbackSlot<v8::Value> handler;
    std::vector<v8::Global<v8::Value>> args;
  };
  std::map<std::uint32_t, TimerHandles> entries_;
  static void FireTimer(const v8::FunctionCallbackInfo<v8::Value>&);
};
