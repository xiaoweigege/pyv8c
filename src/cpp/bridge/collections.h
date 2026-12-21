#pragma once
#include "bridge/state.h"
#include <data.h>

namespace pyv8c::bridge {
void ReturnIterator(State&, const Info&, const DataReply&);
void ForEach(State&, const Info&, std::uint64_t cursor);
void ReturnPromise(State&, const Info&, std::uint64_t ticket);
}  // namespace pyv8c::bridge
