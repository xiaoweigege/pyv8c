#include "bridge/effects.h"
#include "bridge/data.h"
#include <effects.h>
#include <stdexcept>

namespace pyv8c::bridge {
void ReturnPromise(State& state, const Info& info, std::uint64_t ticket) {
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  v8::Local<v8::Promise::Resolver> resolver;
  if (!v8::Promise::Resolver::New(ctx).ToLocal(&resolver)) {
    bindings_discard_read(state.session, state.RealmId(ctx), ticket);
    return;
  }
  if (ticket) {
    const auto value = ctx->GetEmbedderData(state.ResolverKey());
    auto table = value->IsMap() ? value.As<v8::Map>() : v8::Map::New(vm);
    if (!value->IsMap()) ctx->SetEmbedderData(state.ResolverKey(), table);
    if (table->Set(ctx, v8::BigInt::NewFromUnsigned(vm, ticket), resolver).IsEmpty()) {
      bindings_discard_read(state.session, state.RealmId(ctx), ticket);
      return;
    }
  }
  info.GetReturnValue().Set(resolver->GetPromise());
}
}  // namespace pyv8c::bridge

namespace pyv8c {
namespace {
bool Settle(bridge::State& state, v8::Local<v8::Context> ctx, std::uint64_t ticket,
            const bridge::DataReply& output) {
  auto* vm = state.vm;
  auto table = ctx->GetEmbedderData(state.ResolverKey()).As<v8::Map>();
  auto key = v8::BigInt::NewFromUnsigned(vm, ticket);
  v8::Local<v8::Value> entry;
  if (!table->Get(ctx, key).ToLocal(&entry) || !table->Delete(ctx, key).FromMaybe(false)) return false;
  auto resolver = entry.As<v8::Promise::Resolver>();
  auto value = bridge::DataValue(vm, output);
  if (!value.IsEmpty()) return resolver->Resolve(ctx, value).FromMaybe(false);
  if (vm->IsExecutionTerminating()) return false;
  auto error = v8::Exception::RangeError(v8::String::NewFromUtf8Literal(vm, "Result is too large"));
  return resolver->Reject(ctx, error).FromMaybe(false);
}

struct Firing {
  bridge::Session* session;
  bridge::Id realm;
  bool Complete() {
    if (!session) return false;
    const bool repeat = bindings_finish_timer(session, realm, true);
    session = nullptr;
    return repeat;
  }
  ~Firing() {
    if (session) bindings_finish_timer(session, realm, false);
  }
};

bool InvokeTimer(v8::Isolate* vm, v8::Local<v8::Context> ctx, v8::Local<v8::Value> callback) {
  if (callback->IsString()) {
    v8::Local<v8::Script> script;
    return v8::Script::Compile(ctx, callback.As<v8::String>()).ToLocal(&script) &&
           !script->Run(ctx).IsEmpty();
  }
  if (!callback->IsArray()) throw std::logic_error("Invalid timer callback");
  const auto values = callback.As<v8::Array>();
  v8::Local<v8::Value> fn;
  if (!values->Get(ctx, 0).ToLocal(&fn)) return false;
  v8::LocalVector<v8::Value> args(vm);
  for (std::uint32_t i = 1; i < values->Length(); ++i) {
    v8::Local<v8::Value> value;
    if (!values->Get(ctx, i).ToLocal(&value)) return false;
    args.push_back(value);
  }
  return !fn.As<v8::Function>()->Call(ctx, ctx->Global(), static_cast<int>(args.size()), args.data()).IsEmpty();
}
}  // namespace

std::uint64_t Bindings::TaskWait(const Realm& realm) const noexcept {
  return bridge::bindings_task_wait(state_->session, realm.id());
}

Result Bindings::RunTask(Realm& realm) {
  bridge::Task task{};
  bridge::DataResult payload;
  if (!bridge::bindings_begin_task(state_->session, realm.id(), &payload, &task))
    throw std::logic_error("Invalid task destination");
  const auto id = task.timer;
  if (!id && !task.resolver) return {Result::Ok, {}};
  Firing firing{id ? state_->session : nullptr, realm.id()};
  auto* vm = state_->vm;
  v8::Isolate::Scope entered(vm);
  v8::HandleScope handles(vm);
  const auto ctx = realm.context();
  v8::Context::Scope scope(ctx);
  v8::TryCatch caught(vm);
  v8::Local<v8::Map> table;
  v8::Local<v8::Value> callback, key;
  bool ok;
  if (task.resolver) {
    ok = Settle(*state_, ctx, task.resolver, payload);
  } else {
    table = ctx->GetEmbedderData(state_->TimerKey()).As<v8::Map>();
    key = v8::Integer::NewFromUnsigned(vm, id);
    // Take the root out before JS. Termination must unwind without V8 calls.
    if (!table->Get(ctx, key).ToLocal(&callback) || !table->Delete(ctx, key).FromMaybe(false)) {
      if (caught.HasTerminated() || vm->IsExecutionTerminating()) return {Result::Terminated, {}};
      throw std::logic_error("Missing timer callback");
    }
    ok = InvokeTimer(vm, ctx, callback);
  }
  if (caught.HasTerminated() || vm->IsExecutionTerminating()) return {Result::Terminated, {}};
  std::string error;
  if (!ok) {
    auto message = caught.Message();
    if (!message.IsEmpty()) {
      v8::String::Utf8Value text(vm, message->Get());
      if (*text) error.assign(*text, text.length());
    }
    caught.Reset();
  }
  // Keep the Rust firing scope through the checkpoint. A Promise can clear
  // the current interval or register another nested timer.
  ctx->GetMicrotaskQueue()->PerformCheckpoint(vm);
  if (caught.HasTerminated() || vm->IsExecutionTerminating()) return {Result::Terminated, {}};
  if (firing.Complete() && table->Set(ctx, key, callback).IsEmpty()) {
    bridge::bindings_discard_timer(state_->session, realm.id(), id);
    if (caught.HasTerminated() || vm->IsExecutionTerminating()) return {Result::Terminated, {}};
    throw std::runtime_error("Failed to retain timer callback");
  }
  return {ok ? Result::Ok : Result::Exception, std::move(error)};
}
}  // namespace pyv8c
