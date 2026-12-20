#pragma once
#include <cstdint>
#include <cstddef>

// Immutable installation data borrowed from the Rust session. No Web API opcodes.
namespace pyv8c::bridge {
using Id = std::uint32_t;
constexpr Id absent = UINT32_MAX;
enum class Site : Id { Interface, Prototype, Instance };
enum class Kind : Id {
  Accessor,
  Method,
  Constant,
  Constructor,
  ArrayIntrinsic,
  Alias,
  Unscopables,
  ToStringTag,
  ObjectIntrinsic,
  Undefined
};
enum class Route : Id { Stub, Illegal, Rejected, Global, Native, Dictionary, Effect, Service };
enum class Shape : Id { Constructor, Callback, Namespace, Prototype };
struct Interface {
  Id name, parent, first, count, slot, flags, length, prototype_flags;
  Shape shape;
  Id deferred;
};
struct Member {
  Id name;
  Site site;
  Kind kind;
  Id flags, length, slot, setter, value, unscopable;
};
struct Slot {
  Id owner, member;
  Route route;
  Id first, count;
};
struct Arg {
  Id name, index;
  double fallback;
};
struct View {
  Id version, size, window, count;
  const Interface* interfaces;
  const Member* members;
  const Slot* slots;
  const Arg* args;
  const char* strings;
};
struct Field {
  const char* name;
  std::size_t len;
  double value;
};
struct Reply {
  enum Type : Id { Undefined, Number, Object, Record } type;
  Id interface_id;
  std::uint64_t object;
  double number;
  const Field* fields;
  std::size_t count;
};
static_assert(sizeof(View) == 56 && sizeof(Interface) == 40 && sizeof(Member) == 36 && sizeof(Slot) == 20);
static_assert(sizeof(Reply) == 40 && sizeof(Arg) == 16 && sizeof(Field) == 24);
struct Session;
extern "C" {
Session* bindings_open(const std::uint8_t*, std::size_t, View*, char*, std::size_t) noexcept;
void bindings_miss(Session*, Id) noexcept;
const char* bindings_report(Session*, bool, std::size_t*) noexcept;
void bindings_close(Session*) noexcept;
Id bindings_override(const Session*, const char*, const char*, const char*, const char*) noexcept;
bool bindings_override_receiver(const Session*, Id, std::uint64_t, bool) noexcept;
bool bindings_accepts(const Session*, Id slot, std::uint64_t object) noexcept;
bool bindings_call(Session*, Id slot, std::uint64_t object, const double*, std::size_t, Reply*) noexcept;
void bindings_release(Session*, std::uint64_t object) noexcept;
}
}  // namespace pyv8c::bridge
