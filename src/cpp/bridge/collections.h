#pragma once
#include "bridge/state.h"
#include <effects.h>

namespace pyv8c::bridge {
void ReturnIterator(State&, const Info&, const Effect&);
void ReturnPromise(State&, const Info&, const Effect&);
}  // namespace pyv8c::bridge
