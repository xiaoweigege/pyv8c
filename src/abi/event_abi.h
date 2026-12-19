#pragma once
#include "host_action_abi.h"

enum class ListenerOp : std::uint32_t { Add = 1, Remove = 2, GetHandler = 3, SetHandler = 4, CreateObject = 5, ReleaseObject = 6, TrustedDispatch = 7, Dispatch = 8, Signal = 9 };
struct ListenerInput {
  ListenerOp op;
  std::uint32_t flags = 0;
  std::uint64_t realm = 0, node = 0, object = 0, identity = 0;
  HostBytes name{};
};
struct EventCall {
  std::uint64_t callback, target, current;
  std::uint32_t phase;
  std::uint8_t bubbles, once, handler, reserved;
};
static_assert(sizeof(ListenerInput) == 56 && alignof(ListenerInput) == 8 &&
              offsetof(ListenerInput, realm) == 8 && offsetof(ListenerInput, identity) == 32 &&
              offsetof(ListenerInput, name) == 40);
static_assert(sizeof(EventCall) == 32 && alignof(EventCall) == 8 &&
              offsetof(EventCall, current) == 16 && offsetof(EventCall, phase) == 24 &&
              offsetof(EventCall, reserved) == 31);
struct EventState;
using EventExecutor = HostOutcome (*)(void*, const EventCall*, bool* returned_false) noexcept;
enum class RejectionSignal : std::uint32_t { Collect, Catch, Checkpoint, Notify, Finish, PostFailed };
enum class RejectionAction : std::uint32_t { Wait, Queue, DispatchUnhandled, DispatchHandled, Release };
extern "C" {
RejectionAction pyv8c_rejection_advance(std::uint32_t*, RejectionSignal);
std::int32_t pyv8c_event_listener(Runtime*, const ListenerInput*, std::uint64_t*);
std::int32_t pyv8c_event_retired(Runtime*, std::uint64_t*, std::size_t capacity, std::size_t* count);
std::int32_t pyv8c_event_dispatch(Runtime*, const ListenerInput*, EventState*, EventExecutor, void*);
}
