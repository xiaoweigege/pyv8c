#include "bridge/effects.h"
#include "bridge/state.h"
#include <effects.h>
#include <stdexcept>

namespace pyv8c {
namespace bridge {
void RetireTimeline(v8::Local<v8::Context> ctx) noexcept {
  auto* state = static_cast<State*>(ctx->GetEmbedderData(State::kState).As<v8::External>()->Value(
      v8::kExternalPointerTypeTagDefault));
  bindings_close_timeline(state->session, state->RealmId(ctx));
  // A retained object from the detached Context must not root its callbacks.
  ctx->SetEmbedderData(state->TimerKey(), v8::Undefined(state->vm));
}
}  // namespace bridge

namespace {
struct Firing {
  bridge::Session* session;
  bridge::Id realm;
  bool Complete() {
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

std::uint64_t Bindings::TimerWait(const Realm& realm) const noexcept {
  return bridge::bindings_timer_wait(state_->session, realm.id());
}

Result Bindings::RunTimer(Realm& realm) {
  const auto id = bridge::bindings_begin_timer(state_->session, realm.id());
  if (!id) return {Result::Ok, {}};
  Firing firing{state_->session, realm.id()};
  auto* vm = state_->vm;
  v8::Isolate::Scope entered(vm);
  v8::HandleScope handles(vm);
  const auto ctx = realm.context();
  v8::Context::Scope scope(ctx);
  v8::TryCatch caught(vm);
  auto table = ctx->GetEmbedderData(state_->TimerKey()).As<v8::Map>();
  const auto key = v8::Integer::NewFromUnsigned(vm, id);
  v8::Local<v8::Value> callback;
  // Take the root out before entering JS. Termination must be able to
  // unwind without a single V8 operation to release a repeating callback.
  if (!table->Get(ctx, key).ToLocal(&callback) || !table->Delete(ctx, key).FromMaybe(false)) {
    if (caught.HasTerminated() || vm->IsExecutionTerminating()) return {Result::Terminated, {}};
    throw std::logic_error("Missing timer callback");
  }
  const bool ok = InvokeTimer(vm, ctx, callback);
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
