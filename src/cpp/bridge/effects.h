#pragma once
#include <cstdint>
#include <v8.h>

namespace pyv8c::bridge {
struct State;
void RetireTimeline(v8::Local<v8::Context>) noexcept;
bool DispatchLifecycle(v8::Local<v8::Context>, bool window, const char* name, bool bubbles);
void ExecuteEffect(State&, std::uint32_t slot, const v8::FunctionCallbackInfo<v8::Value>&);
}  // namespace pyv8c::bridge
