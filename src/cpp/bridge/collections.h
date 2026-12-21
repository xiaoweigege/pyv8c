#pragma once
#include "bridge/state.h"
#include <data.h>

namespace pyv8c::bridge {
void ReturnIterator(State&, const Info&, const DataReply&);
void ForEach(State&, const Info&, std::uint64_t cursor);
}  // namespace pyv8c::bridge
