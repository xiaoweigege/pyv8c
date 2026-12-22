#pragma once
#include <cstdint>
#include <v8.h>

namespace pyv8c::bridge {
struct State;
std::uint64_t GlobalId(State&, v8::Local<v8::Context>);
void CancelLoad(v8::Local<v8::Context>) noexcept;
void ResetDelivery(v8::Local<v8::Context>) noexcept;
void RetireRealm(v8::Local<v8::Context>) noexcept;
bool DispatchLifecycle(v8::Local<v8::Context>, bool window, const char* name, bool bubbles, bool top_level);
bool DispatchTrusted(State&, std::uint64_t target, const char* name, bool top_level);
bool DispatchNativeEvent(State&, std::uint64_t target, v8::Local<v8::Object> event, bool top_level);
bool RetainRelated(State&, v8::Local<v8::Object> owner, std::uint64_t id);
v8::Local<v8::Value> RetainedValue(State&, std::uint64_t id);
bool DeliverDeadline(State&, std::uint64_t id);
void ExecuteEffect(State&, std::uint32_t slot, const v8::FunctionCallbackInfo<v8::Value>&);
}  // namespace pyv8c::bridge
