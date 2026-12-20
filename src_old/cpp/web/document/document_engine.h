#pragma once
#include "dom_abi.h"
#include "host_action_abi.h"
#include "resource_abi.h"
#include "v8.h"
#include <cstdint>

class WebSession;

// Owns only V8-facing document callbacks and executes actions selected by Rust.
class DocumentEngine final {
public:
  explicit DocumentEngine(WebSession &session) : session_(session) {}
  void ScheduleLoad(std::uint64_t realm);
private:
  friend class WebSession;
  static std::int32_t StartDocumentFetch(void*, std::uint64_t, std::uint64_t,
                                         std::uint64_t, HostBytes, HostBytes,
                                         std::uint64_t*) noexcept;
  static std::int32_t Cancel(void*, const std::uint64_t*, std::size_t) noexcept;
  static std::int32_t Queue(void*, std::uint64_t, std::uint64_t) noexcept;
  static HostOutcome ExecuteHostAction(void *, const HostActionView *) noexcept;
  static void ContinueLoad(const v8::FunctionCallbackInfo<v8::Value> &);
  void Drive(std::uint64_t realm, DocumentTurn turn);

  WebSession &session_;
};
