#pragma once
#include "web/web_session.h"
#include "idl/policy.h"

// Owner only. No directory, command queue, waiter or thread in the adapter.
struct EngineSession {
  V8Runtime host;
  window_plan::Policy policy;
  std::unique_ptr<WebSession> web;
  explicit EngineSession(Runtime*, const idl_abi::WindowPlan&);
  template<class F> int Enter(F&& f) noexcept {
    try {
      int status = 255;
      if (host.Run([&](auto&) { status = f(); return true; })) return status;
    } catch (...) {}
    return 255;
  }
};
