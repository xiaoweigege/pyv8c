#pragma once
#include "bridge/state.h"
#include <effects.h>

namespace pyv8c::bridge {
bool ReadObserver(State&, const Info&, const EffectSpec&, EffectArgs&, std::vector<std::uint16_t>&);
void ApplyObserver(State&, const Info&, const Effect&);
bool QueueObservation(State&, v8::Local<v8::Object>, const ObjectLink&);
void ResetObservers(State&, v8::Local<v8::Context>, bool retiring) noexcept;
}  // namespace pyv8c::bridge
