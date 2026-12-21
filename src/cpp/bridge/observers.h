#pragma once
#include "bridge/state.h"
#include <effects.h>

namespace pyv8c::bridge {
void ApplyObserver(State&, const Info&, const Effect&);
bool QueueObservation(State&, v8::Local<v8::Object>, const ObjectLink&);
void ResetObservers(State&, v8::Local<v8::Context>, bool retiring) noexcept;
}  // namespace pyv8c::bridge
