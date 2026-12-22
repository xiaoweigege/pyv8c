#pragma once
#include "bridge.h"

namespace pyv8c::bridge {
struct EffectArgs {
  std::uint64_t receiver, argument, callback;
  const std::uint16_t* text;
  std::size_t length;
  Id bits, present;
  const std::uint64_t* values;  // Borrowed native IDs or IEEE-754 number bits after conversion.
  std::size_t count;
};
struct Effect {
  enum Kind : Id {
    Undefined,
    Boolean,
    Integer,
    Text,
    Bind,
    Retain,
    Release,
    Associate,
    Invoke,
    Reference,
    Sequence,
    Throw,
    Enqueue,
    Schedule,
    Cancel,
    Detail,
    DetailSlot,
    Observer,
    Watch,
    Disconnect,
    Take,
    Handler,
    SetHandler,
    Commands,
    ThrowValue,
    Number
  } kind;
  bool release, checkpoint, handler, refresh;
  std::uint64_t value;
  // Synchronous borrow. Text: UTF-16; Take/Sequence/observer Invoke: wrapper IDs;
  // Disconnect: ObserverRelease. Consume before calling JS or Rust again.
  const void* data;
  std::size_t length;
  std::uint64_t related;
};
// Ordered V8 actions. Copy the borrowed array before calling back into Rust.
struct EffectCommand {
  enum Op : Id {
    Create, Link, Unlink, StoreArgument, StoreObject, CopyValue,
    Release, Reject, Dispatch, Hold, Subscribe, Unsubscribe
  } op;
  Id destination;  // Brand for Create/StoreObject; resolver Realm for Reject.
  std::uint64_t object, value;
  const char* name;  // Static string, only for Dispatch.
};
static_assert(sizeof(EffectCommand) == 32 && offsetof(EffectCommand, object) == 8);
struct ObserverRelease {
  std::uint64_t observer, target;
  enum Kind : Id { Records, Target, Callback } kind;
};
static_assert(sizeof(ObserverRelease) == 24 && offsetof(Effect, value) == 8);
static_assert(sizeof(EffectArgs) == 64 && sizeof(Effect) == 40);
struct DataReply;
struct Task {
  Id timer, realm;
  std::uint64_t resolver;
  bool load, delivery;
};
static_assert(sizeof(Task) == 24 && offsetof(Task, resolver) == 8);
extern "C" {
Id bindings_open_timeline(Session*, std::uint64_t elapsed_ns) noexcept;
void bindings_close_timeline(Session*, Id realm) noexcept;
std::uint64_t bindings_task_wait(Session*, Id realm) noexcept;
bool bindings_cancel_load(Session*, Id root, Id realm) noexcept;
bool bindings_begin_task(Session*, Id realm, DataReply*, Task*) noexcept;
void bindings_discard_timer(Session*, Id realm, Id timer) noexcept;
bool bindings_finish_timer(Session*, Id realm, bool completed) noexcept;
std::uint64_t bindings_global(Session*, Id realm) noexcept;
bool bindings_lifecycle(Session*, std::uint64_t, const char*, bool, Effect*) noexcept;
bool bindings_begin_external_event(Session*, std::uint64_t target, std::uint64_t event, Effect*) noexcept;
bool bindings_effect(Session*, Id slot, const EffectArgs*, Effect*) noexcept;
bool bindings_observer_batch(Session*, Id realm, Effect*) noexcept;
bool bindings_observer_deliver(Session*, std::uint64_t observer, Effect*) noexcept;
bool bindings_observer_reset(Session*, Id realm, bool retiring, Effect*) noexcept;
bool bindings_event_path(const Session*, std::uint64_t event, const std::uint64_t** handles,
                         std::size_t* count, ServiceReply* links) noexcept;
void bindings_handler_result(Session*, std::uint64_t event, bool returned_false) noexcept;
bool bindings_related(Session*, std::uint64_t owner, Effect*) noexcept;
bool bindings_deadline(Session*, std::uint64_t target, Effect*) noexcept;
bool bindings_resume(Session*, std::uint64_t receiver, std::uint64_t argument, bool cancel, Effect*) noexcept;
}
}  // namespace pyv8c::bridge
