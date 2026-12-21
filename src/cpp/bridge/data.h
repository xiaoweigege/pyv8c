#pragma once
#include "bridge/state.h"
#include <data.h>
#include <functional>

namespace pyv8c::bridge {
bool Each(v8::Local<v8::Context> ctx, v8::Local<v8::Value> iterable,
          const std::function<bool(v8::Local<v8::Value>)>& consume);
void ExecuteData(State&, Id, const Info&);
void ReturnPromise(State&, const Info&, std::uint64_t ticket, std::uint64_t root);
bool RejectPending(State&, std::uint64_t ticket, v8::Local<v8::Value> reason);
bool ApplyActions(State&, std::uint64_t sequence, bool top_level);
// Reply payloads are independent of the Session and of nested JS invocations.
struct DataResult final : DataReply {
  // Synchronous engine-local targets. No V8 values enter the Rust reply.
  v8::Local<v8::Uint8Array> destination;
  const Parameter* fields = nullptr;
  DataResult() : DataReply{} {}
  DataResult(const DataResult&) = delete;
  ~DataResult() { if (storage) bindings_data_drop(storage); }
};
bool ReadData(State&, Id, const Info&, DataResult&, v8::LocalVector<v8::Value>& transfer);
v8::Local<v8::Value> DataValue(v8::Isolate*, const DataReply&);
}  // namespace pyv8c::bridge
