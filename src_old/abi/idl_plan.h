#pragma once
#include <cstddef>
#include <cstdint>
#include "binding_abi.h"

// IDL view ABI 8, x64. Borrowed from Rust until nr_browser_destroy returns.
// Decoded, validated records only. Never reinterpret ZIP bytes as these types.
namespace idl_abi {
inline constexpr std::uint32_t kVersion = 8;

using Byte = std::uint8_t;
using Callback = std::uint16_t;
struct GlobalAccessor { std::uint32_t name; GlobalKey key; Byte flags, setter, reserved; };
struct Interface {
  std::uint32_t name, first;
  std::uint16_t count;
  std::int16_t parent;
  Callback constructor;
  Byte flags, length;
  Byte prototype_flags, shape;
  InstallPhase phase;
  CallTarget target;
  std::uint32_t template_first;
  std::uint16_t template_count, prototype_start, prototype_count;
  Receiver receiver;
  TemplatePolicy template_policy;
};
struct Member {
  std::uint32_t name, value;
  Callback callback, setter;
  Kind kind;
  Destination destination;
  Byte flags;
  Fixed fixed;
  Byte unscopable;
  CallTarget target, set_target;
  Receiver receiver;
  AdapterKind adapter;
};
struct Slice {
  const void* data;
  std::uint32_t count, stride;
};
struct WindowPlan {
  std::uint32_t version, size;
  Slice strings, interfaces, members, globals, object_types, template_rows, anchors;
};

static_assert(sizeof(Interface) == 32 && alignof(Interface) == 4 &&
              offsetof(Interface, parent) == 10 && offsetof(Interface, constructor) == 12);
static_assert(offsetof(Interface, prototype_flags) == 16 && offsetof(Interface, template_first) == 20 &&
              offsetof(Interface, prototype_count) == 28 && offsetof(Interface, receiver) == 30 &&
              offsetof(Interface, template_policy) == 31);
static_assert(sizeof(Member) == 24 && alignof(Member) == 4 &&
              offsetof(Member, callback) == 8 && offsetof(Member, kind) == 12);
static_assert(offsetof(Member, unscopable) == 16 && offsetof(Member, receiver) == 19 &&
              offsetof(Member, adapter) == 20);
static_assert(sizeof(GlobalAccessor) == 8 && alignof(GlobalAccessor) == 4 && offsetof(GlobalAccessor, key) == 4);
static_assert(sizeof(Slice) == 16 && alignof(Slice) == 8 && offsetof(Slice, count) == 8);
static_assert(sizeof(WindowPlan) == 120 && alignof(WindowPlan) == 8 &&
              offsetof(WindowPlan, strings) == 8 && offsetof(WindowPlan, anchors) == 104);
}  // namespace idl_abi
