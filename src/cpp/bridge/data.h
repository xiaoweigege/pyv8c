#pragma once
#include "bridge/state.h"
#include <data.h>
#include <functional>

namespace pyv8c::bridge {
bool Each(v8::Local<v8::Context> ctx, v8::Local<v8::Value> iterable,
          const std::function<bool(v8::Local<v8::Value>)>& consume);
void ExecuteData(State&, Id, const Info&);
// Reply payloads are independent of the Session and of nested JS invocations.
struct DataResult final : DataReply {
  DataResult() : DataReply{} {}
  DataResult(const DataResult&) = delete;
  ~DataResult() { if (storage) bindings_data_drop(storage); }
};
bool ReadData(State&, DataShape, Id, const Info&, DataReply&);
v8::Local<v8::Value> DataValue(v8::Isolate*, const DataReply&);
}  // namespace pyv8c::bridge
