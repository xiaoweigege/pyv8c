#include "bridge/data.h"
#include "bridge/clone.h"
#include "bridge/collections.h"
#include <cstring>
#include <stdexcept>

namespace pyv8c::bridge {
using namespace v8;
namespace {
Local<Value> Strings(Isolate* vm, const DataReply& out) {
  LocalVector<Value> values(vm);
  values.reserve(out.size);
  for (auto item : std::span(static_cast<const Slice*>(out.data), out.size)) {
    Local<String> str;
    if (!String::NewFromUtf8(vm, item.size ? item.data : "", NewStringType::kNormal,
                             static_cast<int>(item.size)).ToLocal(&str)) return {};
    values.push_back(str);
  }
  return Array::New(vm, values.data(), values.size());
}

Local<Object> WriteResult(State& state, const DataResult& out) {
  auto* vm = state.vm;
  auto target = out.destination;
  if (target.IsEmpty() || !out.fields) throw std::logic_error("Missing write-back target");
  if (out.size > target->ByteLength()) throw std::logic_error("Encoding exceeded destination");
  if (out.size) {
    auto* start = static_cast<std::uint8_t*>(target->Buffer()->Data()) + target->ByteOffset();
    std::memcpy(start, out.data, out.size);
  }
  Local<Name> keys[]{state.Text(out.fields[0].name), state.Text(out.fields[1].name)};
  Local<Value> values[]{Number::New(vm, out.number), Number::New(vm, static_cast<double>(out.size))};
  return Object::New(vm, Object::New(vm)->GetPrototype(), keys, values, 2);
}
}  // namespace

Local<Value> DataValue(Isolate* vm, const DataReply& out) {
  if (out.kind == DataReply::Text) {
    if (!out.size) return String::Empty(vm);
    Local<String> text;
    if (out.size > String::kMaxLength ||
        !String::NewFromTwoByte(vm, static_cast<const std::uint16_t*>(out.data), NewStringType::kNormal,
                                static_cast<int>(out.size)).ToLocal(&text)) return {};
    return text;
  }
  auto buffer = ArrayBuffer::New(vm, out.size);
  if (out.size) std::memcpy(buffer->Data(), out.data, out.size);
  if (out.kind == DataReply::Buffer) return buffer;
  return Uint8Array::New(buffer, 0, out.size);
}

void ExecuteData(State& state, Id index, const Info& info) {
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  const auto& slot = state.view.slots[index];
  if (!info.IsConstructCall() && !bindings_receiver(state.session, index, state.Unwrap(info.This()),
                                                   info.This() == ctx->Global())) {
    vm->ThrowException(Exception::TypeError(String::NewFromUtf8Literal(vm, "Illegal invocation")));
    return;
  }
  if (static_cast<Id>(info.Length()) < slot.required) {
    vm->ThrowException(Exception::TypeError(String::NewFromUtf8Literal(vm, "Missing argument")));
    return;
  }
  DataResult out;
  LocalVector<Value> transfer(vm);
  if (!ReadData(state, index, info, out, transfer)) return;
  if (slot.count && state.view.parameters[slot.first].kind == Parameter::Serialize)
    return StructuredClone(state, info, transfer);
  auto result = info.GetReturnValue();
  switch (out.kind) {
    case DataReply::Undefined: return;
    case DataReply::Null: return result.SetNull();
    case DataReply::Boolean: return result.Set(out.handle != 0);
    case DataReply::Number: return result.Set(out.number);
    case DataReply::Date: {
      Local<Value> date;
      if (Date::New(ctx, out.number).ToLocal(&date)) result.Set(date);
      return;
    }
    case DataReply::Encoded: return result.Set(WriteResult(state, out));
    case DataReply::Text:
    case DataReply::Buffer:
    case DataReply::Bytes:
    case DataReply::Strings: {
      auto value = out.kind == DataReply::Strings ? Strings(vm, out) : DataValue(vm, out);
      if (value.IsEmpty()) {
        if (!vm->IsExecutionTerminating())
          vm->ThrowException(Exception::RangeError(String::NewFromUtf8Literal(vm, "Result is too large")));
        return;
      }
      result.Set(value);
      return;
    }
    case DataReply::Bind: return state.Bind(info.This(), out.handle, slot.owner);
    case DataReply::Object:
    case DataReply::SameObject:
    case DataReply::Throw: {
      auto realm = ctx;
      if (out.kind == DataReply::SameObject && !info.This()->GetCreationContext().ToLocal(&realm)) return;
      auto value = state.Wrap(realm, out.brand, out.handle);
      if (value.IsEmpty()) return;
      if (out.kind == DataReply::Throw) {
        vm->ThrowException(value);
        return;
      }
      if (out.kind == DataReply::SameObject) {
        auto key = Private::ForApi(vm, state.Text(slot.member));
        if (!info.This()->SetPrivate(ctx, key, value).FromMaybe(false)) return;
      }
      return result.Set(value);
    }
    case DataReply::TypeError:
    case DataReply::RangeError: {
      Local<String> message;
      if (String::NewFromUtf8(vm, static_cast<const char*>(out.data), NewStringType::kNormal,
                              static_cast<int>(out.size)).ToLocal(&message))
        vm->ThrowException(out.kind == DataReply::TypeError ? Exception::TypeError(message)
                                                           : Exception::RangeError(message));
      return;
    }
    case DataReply::Iterator: return ReturnIterator(state, info, out);
    case DataReply::ForEach: return ForEach(state, info, out.handle);
    case DataReply::Deferred: return ReturnPromise(state, info, out.handle);
  }
}
}  // namespace pyv8c::bridge
