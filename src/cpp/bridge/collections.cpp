#include "bridge/collections.h"
#include "bridge/data.h"
#include <stdexcept>

namespace pyv8c::bridge {
using namespace v8;
namespace {
State& Current(Local<Context> ctx) {
  return *static_cast<State*>(
      ctx->GetEmbedderData(State::kState).As<External>()->Value(kExternalPointerTypeTagDefault));
}
Local<Private> Source(Isolate* vm) {
  return Private::ForApi(vm, String::NewFromUtf8Literal(vm, "pyv8c.iterable"));
}

bool ReadItems(Isolate* vm, const Iteration& step, Local<Value>* pair) {
  for (Id i = 0; i < step.count; ++i) {
    auto item = step.items[i];
    Local<String> string;
    if (!String::NewFromUtf8(vm, item.size ? item.data : "", NewStringType::kNormal,
                             static_cast<int>(item.size))
             .ToLocal(&string))
      return false;
    pair[i] = string;
  }
  return true;
}

void Next(const Info& info) {
  auto* vm = info.GetIsolate();
  auto ctx = vm->GetCurrentContext();
  auto& state = Current(ctx);
  auto id = state.Unwrap(info.This());
  Local<Value> source;
  Iteration step{};
  if (!id || !info.This()->GetPrivate(ctx, Source(vm)).ToLocal(&source) || !source->IsObject() ||
      !bindings_next(state.session, state.Unwrap(source.As<Object>()), id, &step)) {
    vm->ThrowException(Exception::TypeError(String::NewFromUtf8Literal(vm, "Illegal invocation")));
    return;
  }
  Local<Value> pair[2];
  if (!ReadItems(vm, step, pair)) return;
  Local<Value> value = Undefined(vm);
  if (step.count == 1) value = pair[0];
  if (step.count == 2) value = Array::New(vm, pair, 2);
  Local<Name> fields[]{String::NewFromUtf8Literal(vm, "value"), String::NewFromUtf8Literal(vm, "done")};
  Local<Value> result[]{value, Boolean::New(vm, !step.count)};
  info.GetReturnValue().Set(Object::New(vm, Object::New(vm)->GetPrototype(), fields, result, 2));
}

// Cache a native iterator template per interface and Realm. The prototype is
// derived from the intrinsic, even when JS has replaced globalThis.Iterator.
Local<Object> Prototype(Local<Context> ctx, Local<String> tag) {
  auto* vm = v8::Isolate::GetCurrent();
  auto key = Private::ForApi(vm, tag);
  Local<Value> value;
  if (!ctx->Global()->GetPrivate(ctx, key).ToLocal(&value)) return {};
  if (value->IsObject()) return value.As<Object>();
  auto intrinsic = ObjectTemplate::New(vm);
  auto proto_key = String::NewFromUtf8Literal(vm, "proto");
  intrinsic->SetIntrinsicDataProperty(proto_key, kIteratorPrototype);
  Local<Object> holder;
  if (!intrinsic->NewInstance(ctx).ToLocal(&holder) || !holder->Get(ctx, proto_key).ToLocal(&value))
    return {};
  auto proto = Object::New(vm);
  auto name = String::NewFromUtf8Literal(vm, "next");
  Local<Function> next;
  if (!Function::New(ctx, Next, {}, 0, ConstructorBehavior::kThrow).ToLocal(&next)) return {};
  next->SetName(name);
  if (!proto->SetPrototype(ctx, value).FromMaybe(false) ||
      !proto->DefineOwnProperty(ctx, name, next, DontEnum).FromMaybe(false) ||
      !proto
           ->DefineOwnProperty(ctx, Symbol::GetToStringTag(vm), tag,
                               static_cast<PropertyAttribute>(DontEnum | ReadOnly))
           .FromMaybe(false) ||
      !ctx->Global()->SetPrivate(ctx, key, proto).FromMaybe(false))
    return {};
  return proto;
}

void Settle(const Info& info) {
  auto* vm = info.GetIsolate();
  auto ctx = vm->GetCurrentContext();
  auto data = info.Data().As<Object>();
  auto& state = Current(ctx);
  const auto ticket = state.Unwrap(data);
  auto resolver = data->GetInternalField(1).As<Value>().As<Promise::Resolver>();
  DataResult output;
  // A discarded checkpoint or retired Realm may have canceled the read.
  if (!bindings_complete(state.session, ticket, &output)) return;
  auto result = DataValue(vm, output);
  if (result.IsEmpty()) {
    if (vm->IsExecutionTerminating()) return;
    auto error = Exception::RangeError(String::NewFromUtf8Literal(vm, "Result is too large"));
    if (resolver->Reject(ctx, error).IsNothing()) return;
    return;
  }
  if (resolver->Resolve(ctx, result).IsNothing()) return;
}
}  // namespace

void ReturnIterator(State& state, const Info& info, const DataReply& output) {
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  Local<String> tag;
  if (!String::NewFromTwoByte(vm, static_cast<const std::uint16_t*>(output.data),
                              NewStringType::kInternalized, static_cast<int>(output.size)).ToLocal(&tag)) {
    return bindings_release(state.session, output.handle);
  }
  auto prototype = Prototype(ctx, tag);
  auto type = ObjectTemplate::New(vm);
  type->SetInternalFieldCount(1);
  Local<Object> iterator;
  if (prototype.IsEmpty() || !type->NewInstance(ctx).ToLocal(&iterator) ||
      !iterator->SetPrototype(ctx, prototype).FromMaybe(false) ||
      !iterator->SetPrivate(ctx, Source(vm), info.This()).FromMaybe(false)) {
    return bindings_release(state.session, output.handle);
  }
  state.Bind(iterator, output.handle);
  info.GetReturnValue().Set(iterator);
}

void ForEach(State& state, const Info& info, std::uint64_t cursor) {
  struct Cursor {
    Session* session;
    std::uint64_t id;
    ~Cursor() { bindings_release(session, id); }
  } release{state.session, cursor};
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  auto source = state.Unwrap(info.This());
  for (;;) {
    HandleScope scope(vm);
    Iteration step{};
    if (!bindings_next(state.session, source, cursor, &step) || !step.count) return;
    Local<Value> pair[2];
    if (!ReadItems(vm, step, pair)) return;
    Local<Value> args[]{pair[1], pair[0], info.This()};
    if (info[0].As<Function>()->Call(ctx, info[1], 3, args).IsEmpty()) return;
  }
}

void ReturnPromise(State& state, const Info& info, std::uint64_t ticket) {
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  Local<Promise::Resolver> resolver;
  if (!Promise::Resolver::New(ctx).ToLocal(&resolver)) {
    bindings_release(state.session, ticket);
    return;
  }
  // The queue owns the resolver. If termination discards the job, the weak
  // wrapper's normal release callback retires the Rust ticket as well.
  auto type = ObjectTemplate::New(vm);
  type->SetInternalFieldCount(2);
  Local<Object> data;
  if (!type->NewInstance(ctx).ToLocal(&data)) {
    bindings_release(state.session, ticket);
    return;
  }
  state.Bind(data, ticket);
  data->SetInternalField(1, resolver);
  Local<Function> task;
  if (!Function::New(ctx, Settle, data, 0, ConstructorBehavior::kThrow).ToLocal(&task)) {
    bindings_release(state.session, ticket);
    return;
  }
  ctx->GetMicrotaskQueue()->EnqueueMicrotask(vm, task);
  info.GetReturnValue().Set(resolver->GetPromise());
}
}  // namespace pyv8c::bridge
