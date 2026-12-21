#pragma once
#include "bridge.h"

namespace pyv8c::bridge {
// Input shapes and engine operations, never API / method IDs. The packed
// option names are NUL-separated UTF-8; an empty name ends the list.
enum class ShapeIn : Id {
  Invalid,
  Empty,
  TextOptions,
  CallbackOptions,
  Wrapped,
  Function,
  Timer,
  TimerId,
  CustomOptions,
  Observer,
  Watch,
  Boolean
};
struct EffectSpec {
  ShapeIn input;
  Id required;
  const char* options;
};
struct EffectArgs {
  std::uint64_t receiver, argument, callback;
  const std::uint16_t* text;
  std::size_t length;
  Id bits, present;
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
    Observer,
    Watch,
    Disconnect,
    Take
  } kind;
  Id release;
  std::uint64_t value;
  const std::uint16_t* text;
  std::size_t length;
};
static_assert(sizeof(EffectSpec) == 16 && sizeof(EffectArgs) == 48 && sizeof(Effect) == 32);
extern "C" {
Id bindings_open_timeline(Session*, std::uint64_t elapsed_ns) noexcept;
void bindings_close_timeline(Session*, Id realm) noexcept;
std::uint64_t bindings_timer_wait(const Session*, Id realm) noexcept;
Id bindings_begin_timer(Session*, Id realm) noexcept;
void bindings_discard_timer(Session*, Id realm, Id timer) noexcept;
bool bindings_finish_timer(Session*, Id realm, bool completed) noexcept;
std::uint64_t bindings_global(Session*) noexcept;
bool bindings_lifecycle(Session*, std::uint64_t, const char*, bool, Effect*) noexcept;
bool bindings_effect_spec(const Session*, Id slot, std::uint64_t receiver, bool global, EffectSpec*) noexcept;
bool bindings_effect(Session*, Id slot, const EffectArgs*, Effect*) noexcept;
const std::uint64_t* bindings_observer_batch(Session*, Id realm, bool all, std::size_t* count) noexcept;
const std::uint64_t* bindings_observer_disconnect(Session*, std::uint64_t observer, bool retiring,
                                                   std::size_t* count) noexcept;
void bindings_observer_delivering(Session*, std::uint64_t observer) noexcept;
bool bindings_event_path(const Session*, std::uint64_t event, const std::uint64_t** handles,
                         std::size_t* count, ServiceReply* links) noexcept;
bool bindings_resume(Session*, std::uint64_t receiver, std::uint64_t argument, bool cancel, Effect*) noexcept;
}
}  // namespace pyv8c::bridge
