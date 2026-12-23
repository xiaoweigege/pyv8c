#pragma once
#include "bridge.h"

// Private owner-thread protocol. V8 handles never cross this boundary.
// All input slices are borrowed only for the duration of a call.
namespace pyv8c::bridge {
struct TraceControl {
  Id max_string;  // zero disables the observation path
  Id filtered;
  // Optional immutable mask per interface, owned by the recorder until close.
  const std::uint8_t* probes;
};
struct TraceProperty {
  enum Kind : Id { Has, Descriptor, Get, Set, Define, Delete } kind;
  Id brand;
  const std::uint16_t* key;
  std::size_t length;
};
struct TraceValue {
  enum Type : Id { Undefined, Null, Boolean, Number, Text, Object, Function, Promise,
                   Symbol, BigInt, Error, Proxy, Unknown } type;
  Id brand;
  std::uint64_t object;
  double number;
  const std::uint16_t* text;
  std::size_t length;
};
struct TraceInput {
  enum Target : Id { Linked, Callback, Fixed, IllegalConstructor };
  Id slot, depth, generation, realm, target, flags;
  const char* script;
  std::size_t script_length;
  TraceValue receiver, value, error;
  const TraceValue* args;
  std::size_t count;
  const TraceProperty* property;  // null for a completed binding
  std::uint64_t call_id;
};
static_assert(sizeof(TraceControl) == 16 && sizeof(TraceValue) == 40 && sizeof(TraceProperty) == 24);
static_assert(sizeof(TraceInput) == 192 && offsetof(TraceInput, property) == 176);
extern "C" {
bool bindings_trace_control(Session*, const char*, std::size_t, TraceControl*,
                            void (*sink)(void*, const char*, std::size_t), void*) noexcept;
bool bindings_trace_select(const Session*, Id, Id, const char*, std::size_t) noexcept;
void bindings_trace_record(Session*, const TraceInput*) noexcept;
}
}  // namespace pyv8c::bridge
