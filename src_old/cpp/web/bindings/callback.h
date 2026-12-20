#pragma once
#include <span>
#include "host_action_abi.h"
#include "v8.h"

namespace webv8 {
// Store only the V8 lease. Rust owns the registration id and invocation policy.
// Take a local snapshot before deleting a once handler or entering user code.
template<class T>
class CallbackSlot {
 public:
  void Register(v8::Isolate* isolate, v8::Local<T> value, bool weak = false) {
    handle_.Reset(isolate, value);
    if (weak) handle_.SetWeak();
  }
  v8::Local<T> Snapshot(v8::Isolate* isolate) const { return handle_.Get(isolate); }
 private:
  v8::Global<T> handle_;
};

template<class Runtime>
HostOutcome InvokeCallback(Runtime& runtime, v8::Local<v8::Context> context,
                           v8::Local<v8::Function> fn, v8::Local<v8::Object> receiver,
                           std::span<v8::Local<v8::Value>> args, bool* returned_false = nullptr) {
  auto* isolate = v8::Isolate::GetCurrent();
  if (isolate->IsExecutionTerminating()) return HostOutcome::Terminated;
  v8::TryCatch errors(isolate);
  errors.SetVerbose(true);
  v8::Local<v8::Value> result;
  if (!runtime.Call(context, fn, receiver, static_cast<int>(args.size()), args.data()).ToLocal(&result))
    return errors.HasTerminated() ? HostOutcome::Terminated : HostOutcome::Exception;
  if (returned_false) *returned_false = result->IsFalse();
  return HostOutcome::Completed;
}
}
