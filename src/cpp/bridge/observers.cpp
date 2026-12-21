#include "bridge/observers.h"
#include "bridge/data.h"
#include <cstring>
#include <stdexcept>

namespace pyv8c::bridge {
namespace {
using namespace v8;

Local<String> NameOf(Isolate* vm, const char* name) {
  return String::NewFromUtf8(vm, name, NewStringType::kInternalized).ToLocalChecked();
}
Local<Private> TargetsKey(Isolate* vm) {
  return Private::ForApi(vm, NameOf(vm, "pyv8c.observers"));
}
Local<Private> CallbackKey(Isolate* vm) {
  return Private::ForApi(vm, NameOf(vm, "pyv8c.observerCallback"));
}
bool Invalid(Isolate* vm, const char* message) {
  vm->ThrowException(Exception::TypeError(NameOf(vm, message)));
  return false;
}

// Consume an IDL sequence once, including non-array iterables. Length-prefix
// each DOMString so neither an empty filter nor embedded NULs lose information.
bool ReadFilter(Local<Context> ctx, Local<Value> value, std::vector<std::uint16_t>& text) {
  auto* vm = Isolate::GetCurrent();
  return Each(ctx, value, [&](Local<Value> element) {
    Local<String> name;
    if (!element->ToString(ctx).ToLocal(&name)) return false;
    auto length = static_cast<Id>(name->Length());
    text.push_back(static_cast<std::uint16_t>(length));
    text.push_back(static_cast<std::uint16_t>(length >> 16));
    auto start = text.size();
    text.resize(start + length);
    if (length) name->Write(vm, 0, length, text.data() + start);
    return true;
  });
}

Local<Set> Records(Local<Object> observer) {
  return observer->GetInternalField(1).As<Value>().As<Set>();
}

Local<Array> Take(Local<Object> observer) {
  auto queue = Records(observer);
  auto records = queue->AsArray();
  queue->Clear();
  return records;
}

void Disconnect(State& state, Local<Context> ctx, Local<Object> observer, bool retire) {
  std::size_t count = 0;
  auto* ids = bindings_observer_disconnect(state.session, state.Unwrap(observer), retire, &count);
  Records(observer)->Clear();
  auto key = TargetsKey(state.vm);
  for (auto id : std::span(ids, count)) {
    auto target = state.Lookup(id);
    Local<Value> registrations;
    if (target.IsEmpty() || !target->GetPrivate(ctx, key).ToLocal(&registrations)) continue;
    if (registrations->IsSet() && registrations.As<Set>()->Delete(ctx, observer).IsNothing()) return;
  }
  if (retire) observer->DeletePrivate(ctx, CallbackKey(state.vm)).FromMaybe(false);
}

// The Rust batch is only borrowed until the next call. Root its wrappers
// locally before entering a listener, which can disconnect another observer.
LocalVector<Object> Batch(State& state, Local<Context> ctx, bool all) {
  std::size_t count = 0;
  auto* ids = bindings_observer_batch(state.session, state.RealmId(ctx), all, &count);
  LocalVector<Object> batch(state.vm);
  for (auto id : std::span(ids, count)) {
    if (auto observer = state.Lookup(id); !observer.IsEmpty()) batch.push_back(observer);
  }
  return batch;
}

void Notify(const Info& info) {
  auto* vm = info.GetIsolate();
  auto ctx = vm->GetCurrentContext();
  auto& state = *static_cast<State*>(ctx->GetEmbedderData(State::kState).As<External>()->Value(
      kExternalPointerTypeTagDefault));
  if (ctx->GetEmbedderData(state.ObserverKey()) != info.Data()) return;
  auto batch = Batch(state, ctx, false);
  ctx->SetEmbedderData(state.ObserverKey(), Undefined(vm));
  info.Data().As<Set>()->Clear();
  for (auto observer : batch) {
    HandleScope handles(vm);
    bindings_observer_delivering(state.session, state.Unwrap(observer));
    if (!Records(observer)->Size()) continue;
    Local<Value> callback;
    if (!observer->GetPrivate(ctx, CallbackKey(vm)).ToLocal(&callback) || !callback->IsFunction()) return;
    Local<Value> args[]{Take(observer), observer};
    TryCatch errors(vm);
    errors.SetVerbose(true);
    Local<Value> ignored;
    if (!callback.As<Function>()->Call(ctx, observer, 2, args).ToLocal(&ignored) &&
        (errors.HasTerminated() || vm->IsExecutionTerminating())) return;
  }
}
}  // namespace

bool ReadObserver(State& state, const Info& info, const EffectSpec& spec, EffectArgs& args,
                  std::vector<std::uint16_t>& text) {
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  if (spec.input == ShapeIn::Observer) {
    args.argument = state.RealmId(ctx);
    return info[0]->IsFunction() || Invalid(vm, "Expected a MutationCallback");
  }
  if (info[0]->IsObject()) args.argument = state.Unwrap(info[0].As<Object>());
  if (!args.argument || !bindings_is_node(state.session, args.argument))
    return Invalid(vm, "Expected a Node");
  if (info[1]->IsNullOrUndefined()) return true;
  if (!info[1]->IsObject()) return Invalid(vm, "Expected a dictionary");
  Id mask = 1;
  for (const char* field = spec.options; *field; field += std::strlen(field) + 1, mask <<= 1) {
    Local<Value> value;
    if (!info[1].As<Object>()->Get(ctx, NameOf(vm, field)).ToLocal(&value)) return false;
    if (value->IsUndefined()) continue;
    args.present |= mask;
    if (mask == 1) {
      if (!ReadFilter(ctx, value, text)) return false;
    } else if (value->BooleanValue(vm)) {
      args.bits |= mask;
    }
  }
  return true;
}

void ApplyObserver(State& state, const Info& info, const Effect& action) {
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  auto observer = info.This();
  switch (action.kind) {
    case Effect::Observer: {
      const auto slot = info.Data().As<Uint32>()->Value();
      state.Bind(observer, action.value, state.view.slots[slot].owner);
      observer->SetInternalField(1, Set::New(vm));
      if (!observer->SetPrivate(ctx, CallbackKey(vm), info[0]).FromMaybe(false)) return;
      return;
    }
    case Effect::Watch: {
      // Only the target retains the observer. A still-live observer cannot
      // keep a disconnected tree alive through its registration.
      auto target = info[0].As<Object>();
      auto key = TargetsKey(vm);
      Local<Value> existing;
      if (!target->GetPrivate(ctx, key).ToLocal(&existing)) return;
      auto registrations = existing->IsSet() ? existing.As<Set>() : Set::New(vm);
      if (registrations->Add(ctx, observer).IsEmpty()) return;
      if (!existing->IsSet() && !target->SetPrivate(ctx, key, registrations).FromMaybe(false)) return;
      return;
    }
    case Effect::Disconnect:
      return Disconnect(state, ctx, observer, false);
    case Effect::Take:
      return info.GetReturnValue().Set(Take(observer));
    default:
      throw std::logic_error("Unexpected observer action");
  }
}

bool QueueObservation(State& state, Local<Object> observer, const ObjectLink& link) {
  Local<Context> ctx;
  if (!observer->GetCreationContext().ToLocal(&ctx)) return false;
  Context::Scope scope(ctx);
  if (link.anchor) {
    auto record = state.Lookup(link.anchor);
    if (record.IsEmpty() || Records(observer)->Add(ctx, record).IsEmpty()) return false;
  }
  auto* vm = state.vm;
  auto key = state.ObserverKey();
  if (link.kind == ObjectLink::Enqueue) {
    auto pending = Set::New(vm);
    Local<Function> task;
    if (!Function::New(ctx, Notify, pending, 0, ConstructorBehavior::kThrow).ToLocal(&task)) return false;
    ctx->SetEmbedderData(key, pending);
    ctx->GetMicrotaskQueue()->EnqueueMicrotask(vm, task);
  }
  auto pending = ctx->GetEmbedderData(key);
  return pending->IsSet() && !pending.As<Set>()->Add(ctx, observer).IsEmpty();
}

void ResetObservers(State& state, Local<Context> ctx, bool retiring) noexcept {
  Context::Scope scope(ctx);
  auto pending = ctx->GetEmbedderData(state.ObserverKey());
  if (pending->IsSet()) pending.As<Set>()->Clear();
  ctx->SetEmbedderData(state.ObserverKey(), Undefined(state.vm));
  for (auto observer : Batch(state, ctx, true)) {
    if (retiring) {
      Disconnect(state, ctx, observer, true);
    } else {
      // A terminated checkpoint discards unrun functions, including the
      // rest of a batch already taken from Rust. Keep active registrations.
      Records(observer)->Clear();
      bindings_observer_delivering(state.session, state.Unwrap(observer));
    }
  }
}
}  // namespace pyv8c::bridge
