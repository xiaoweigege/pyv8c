#pragma once
#include "scheduler_abi.h"
#include "host_action_abi.h"
#include "agent_abi.h"

enum class NavigationOp : std::uint32_t {
  Lookup = 4, Response = 9, ChildRealms = 14,
  BindTransport = 16
};
enum class NavigationAction : std::uint32_t { Ignore, Create, Fetch, Queue, Commit, Notify, Keep, Load, RetireFrame };
struct NavigationHeader { HostBytes name, value; };
static_assert(sizeof(NavigationHeader) == 32 && alignof(NavigationHeader) == 8 &&
              offsetof(NavigationHeader, value) == 16);
struct NavigationInput {
  NavigationOp op;
  std::uint32_t status = 0;
  std::uint64_t realm = 0, node = 0, sequence = 0, deadline = 0;
  HostBytes text{}, body{};
  const NavigationHeader* headers = nullptr;
  std::size_t count = 0;
  std::uint64_t request = 0;
  std::int32_t error = 0;
};
struct NavigationPlan {
  NavigationAction action;
  std::uint32_t same_origin;
  std::uint64_t realm, node, parent, top, sequence, deadline;
  HostBytes url, base;
  AgentOrigin origin;
  const std::uint64_t* children;
  std::size_t count;
  void* owner;
  std::uint64_t cancel;
};
static_assert(sizeof(NavigationInput) == 104 && alignof(NavigationInput) == 8 &&
              offsetof(NavigationInput, text) == 40 && offsetof(NavigationInput, headers) == 72);
static_assert(sizeof(NavigationPlan) == 176 && alignof(NavigationPlan) == 8 &&
              offsetof(NavigationPlan, origin) == 88 && offsetof(NavigationPlan, children) == 144 &&
              offsetof(NavigationPlan, owner) == 160);
extern "C" std::int32_t pyv8c_navigation(Runtime*, const NavigationInput*, NavigationPlan*);
extern "C" void pyv8c_navigation_free(void*);
extern "C" void pyv8c_page_response(Runtime*, std::uint64_t, int, std::uint32_t, HostBytes, HostBytes);
