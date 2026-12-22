#pragma once
#include "data.h"

namespace pyv8c::bridge {
// Rust pins every borrowed span until bindings_finish_message(). The event
// handle is the delivery ticket and already carries MessageEvent metadata.
struct Delivery {
  enum : Id { Failed = 1 };
  std::uint64_t ticket;
  const std::uint8_t* bytes;
  std::size_t byte_count;
  const std::uint16_t* origin;
  std::size_t origin_length;
  Id flags;
  DataObject event;
  const DataObject* objects;
  std::size_t object_count;
  const DataObject* ports;
  std::size_t port_count;
};
static_assert(sizeof(Delivery) == 96 && offsetof(Delivery, event) == 48);
extern "C" {
bool bindings_take_message(Session*, std::uint64_t target, Id realm, Delivery*) noexcept;
void bindings_finish_message(Session*, std::uint64_t event) noexcept;
}
}  // namespace pyv8c::bridge
