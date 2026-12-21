#pragma once
#include <cstdint>
#include <v8.h>

namespace pyv8c::bridge {
struct State;
std::uint64_t GlobalId(State&, v8::Local<v8::Context>);
void ResetDelivery(v8::Local<v8::Context>) noexcept;
void RetireRealm(v8::Local<v8::Context>) noexcept;
bool DispatchLifecycle(v8::Local<v8::Context>, bool window, const char* name, bool bubbles, bool top_level);
void ExecuteEffect(State&, std::uint32_t slot, const v8::FunctionCallbackInfo<v8::Value>&);
}  // namespace pyv8c::bridge
