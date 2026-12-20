#pragma once

// Shared Rust/C++ Runtime ABI contract. Keep version, values and layouts
// synchronized with src/rust/core/src/abi and tools/check_layout.py.

#include <cstdint>
#include <cstddef>

inline constexpr std::uint32_t kRuntimeAbiVersion = 4;
static_assert(kRuntimeAbiVersion == 4);

extern "C" {
enum class RuntimeStatus : std::int32_t {
  Ok = 0,
  InvalidArgument = 1,
  Overflow = 2,
  WrongThread = 3,
  Closed = 4,
  UnknownObject = 5,
  InvalidCharacter = 6,
  HierarchyRequest = 7,
  NotFound = 8,
  Syntax = 9,
  NotSupported = 10,
  StaleDocument = 11,
  Pending = 12,
  AlreadySettled = 13,
  TimedOut = 14,
  ProviderFailure = 15,
  Panic = 255,
};
static_assert(sizeof(RuntimeStatus) == sizeof(std::int32_t));
#define PYV8C_ASSERT_STATUS(name, value) \
  static_assert(static_cast<std::int32_t>(RuntimeStatus::name) == value)
PYV8C_ASSERT_STATUS(Ok, 0);
PYV8C_ASSERT_STATUS(InvalidArgument, 1);
PYV8C_ASSERT_STATUS(Overflow, 2);
PYV8C_ASSERT_STATUS(WrongThread, 3);
PYV8C_ASSERT_STATUS(Closed, 4);
PYV8C_ASSERT_STATUS(UnknownObject, 5);
PYV8C_ASSERT_STATUS(InvalidCharacter, 6);
PYV8C_ASSERT_STATUS(HierarchyRequest, 7);
PYV8C_ASSERT_STATUS(NotFound, 8);
PYV8C_ASSERT_STATUS(Syntax, 9);
PYV8C_ASSERT_STATUS(NotSupported, 10);
PYV8C_ASSERT_STATUS(StaleDocument, 11);
PYV8C_ASSERT_STATUS(Pending, 12);
PYV8C_ASSERT_STATUS(AlreadySettled, 13);
PYV8C_ASSERT_STATUS(TimedOut, 14);
PYV8C_ASSERT_STATUS(ProviderFailure, 15);
PYV8C_ASSERT_STATUS(Panic, 255);
#undef PYV8C_ASSERT_STATUS

struct Runtime;
std::uint32_t pyv8c_runtime_abi_version();
Runtime* pyv8c_runtime_create();
std::int32_t pyv8c_runtime_close(Runtime*);
std::int32_t pyv8c_runtime_destroy(Runtime*);
}
