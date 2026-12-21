#pragma once
#include "bridge/state.h"

namespace pyv8c::bridge {
void StructuredClone(State&, const Info&, const v8::LocalVector<v8::Value>& transfer);
}  // namespace pyv8c::bridge
