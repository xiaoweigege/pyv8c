#pragma once
// Test-only symbols, absent from production Runtime builds.
#include "runtime_abi.h"
extern "C" {
struct CounterStats {
  std::uint64_t created;
  std::uint64_t released;
  std::uint64_t live;
};
static_assert(sizeof(CounterStats) == 24);
static_assert(offsetof(CounterStats, released) == 8);
static_assert(offsetof(CounterStats, live) == 16);
std::int32_t pyv8c_runtime_add_i32(std::int32_t left, std::int32_t right,
                                  std::int32_t* out_result);
std::int32_t pyv8c_runtime_counter_create(Runtime*, std::int32_t, std::uint64_t*);
std::int32_t pyv8c_runtime_counter_read(Runtime*, std::uint64_t, std::int32_t*);
std::int32_t pyv8c_runtime_counter_release(Runtime*, std::uint64_t);
std::uint64_t pyv8c_test_next_resource(Runtime*);
std::int32_t pyv8c_test_realm_closes(Runtime*, std::uint64_t realm, std::uint64_t* count);
std::int32_t pyv8c_runtime_stats(Runtime*, CounterStats*);
}
