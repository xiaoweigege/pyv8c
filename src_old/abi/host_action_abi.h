#pragma once
#include "runtime_abi.h"
#include <cstddef>
#include <string_view>

inline constexpr std::uint32_t kHostActionAbiVersion = 11;
static_assert(kHostActionAbiVersion == 11);
enum class HostActionKind : std::uint32_t {
  ExecuteClassic = 1, DispatchEvent = 2
};
enum class HostOutcome : std::uint32_t { Completed = 0, Exception = 1, Terminated = 2, HostFailure = 3 };
struct HostBytes {
  const char* data;
  std::size_t len;
  static HostBytes From(std::string_view text) { return {text.data(), text.size()}; }
};
static_assert(sizeof(HostBytes) == 16 && alignof(HostBytes) == 8 &&
              offsetof(HostBytes, data) == 0 && offsetof(HostBytes, len) == 8);
enum class DocumentTurn : std::uint32_t { Schedule = 1, Resume };
struct HostActionView {
  HostActionKind kind;
  std::uint32_t reserved;
  std::uint64_t realm, node;
  HostBytes url, source;
};
static_assert(sizeof(HostActionView) == 56 &&
              alignof(HostActionView) == 8 &&
              offsetof(HostActionView, realm) == 8 && offsetof(HostActionView, node) == 16 &&
              offsetof(HostActionView, url) == 24 && offsetof(HostActionView, source) == 40);
// Synchronous owner-only views.
struct NavigationPlan;
enum class WebEffect : std::uint32_t {
  Fetches = 1, ReleaseObserver, Timers, Events, Resources, InvalidateCallbacks, Nodes,
  ClearRealms, Templates, ClearChildren, ClearSessionSlots, PublishChildren, QueueObserver, DetachForReplace, Detach, ReleaseEvents
};
struct WebHost {
  void* context;
  std::int32_t (*effect)(void*, WebEffect, std::uint64_t) noexcept;
  std::int32_t (*frame)(void*, const NavigationPlan*) noexcept;
  HostOutcome (*execute)(void*, const HostActionView*) noexcept;
  std::int32_t (*fetch)(void*, std::uint64_t, std::uint64_t, std::uint64_t, HostBytes, HostBytes, std::uint64_t*) noexcept;
  std::int32_t (*queue)(void*, std::uint64_t, std::uint64_t) noexcept;
  std::int32_t (*cancel)(void*, const std::uint64_t*, std::size_t) noexcept;
  std::int32_t (*open)(void*, const NavigationPlan*, std::uint64_t*) noexcept;
  std::int32_t (*install)(void*, const NavigationPlan*, std::uint64_t) noexcept;
};
static_assert(sizeof(WebHost) == 72 && alignof(WebHost) == 8 &&
              offsetof(WebHost, context) == 0 && offsetof(WebHost, effect) == 8 &&
              offsetof(WebHost, frame) == 16 && offsetof(WebHost, execute) == 24 &&
              offsetof(WebHost, fetch) == 32 && offsetof(WebHost, queue) == 40 &&
              offsetof(WebHost, cancel) == 48 && offsetof(WebHost, open) == 56 && offsetof(WebHost, install) == 64);
extern "C" {
std::uint32_t pyv8c_host_action_abi_version();
std::int32_t pyv8c_web_install(Runtime*, const WebHost*, std::uint64_t);
std::int32_t pyv8c_web_commit(Runtime*, const WebHost*, std::uint64_t, std::uint64_t, std::uint64_t, std::uint64_t*);
std::int32_t pyv8c_document_drive(Runtime*, const WebHost*, std::uint64_t, DocumentTurn);
std::int32_t pyv8c_document_response(Runtime*, const WebHost*, std::uint64_t, std::uint64_t, std::uint32_t, HostBytes, HostBytes);
std::int32_t pyv8c_web_cleanup(Runtime*, const WebHost*, std::uint64_t, bool detach);
}
