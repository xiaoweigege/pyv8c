#pragma once
#include "lifecycle_abi.h"

inline constexpr std::uint32_t kAgentAbiVersion = 3;
static_assert(kAgentAbiVersion == 3);

// Effective origin supplied by the creation/navigation policy. Not a URL.
// kind: 0 fresh opaque, 1 canonical tuple, 2 inherit an existing Realm.
struct AgentOrigin {
  std::uint32_t kind = 0, reserved = 0;
  std::uint64_t inherit_realm = 0;
  const std::uint8_t* scheme = nullptr;
  std::size_t scheme_len = 0;
  const std::uint8_t* host = nullptr;
  std::size_t host_len = 0;
  std::uint16_t port = 0;
  std::uint16_t padding[3]{};
};
static_assert(sizeof(AgentOrigin) == 56 && offsetof(AgentOrigin, port) == 48);
static_assert(alignof(AgentOrigin) == 8 && offsetof(AgentOrigin, inherit_realm) == 8 &&
              offsetof(AgentOrigin, scheme) == 16 && offsetof(AgentOrigin, scheme_len) == 24 &&
              offsetof(AgentOrigin, host) == 32 && offsetof(AgentOrigin, host_len) == 40);
static_assert(offsetof(AgentOrigin, kind) == 0 && offsetof(AgentOrigin, reserved) == 4 &&
              offsetof(AgentOrigin, port) == 48 && offsetof(AgentOrigin, padding) == 50);
extern "C" std::uint32_t pyv8c_agent_abi_version();
extern "C" std::int32_t pyv8c_agent_release(Runtime*, std::uint64_t realm, std::uint64_t* last_agent);
extern "C" std::int32_t pyv8c_agent_bind(Runtime*, DocumentToken, std::uint64_t realm,
                                      const AgentOrigin*, std::uint64_t* agent);
enum class WindowKey : std::uint32_t { Check, Name, ToStringTag, HasInstance, IsConcatSpreadable, OtherSymbol, Index };
enum class WindowAccess : std::uint32_t { Deny, SameOrigin, Window, Parent, Top, Length, Closed, Null, Undefined, Child };
extern "C" std::int32_t pyv8c_agent_access(Runtime*, std::uint64_t caller, std::uint64_t target,
                                       const std::uint8_t*, std::size_t, WindowKey, WindowAccess*);
