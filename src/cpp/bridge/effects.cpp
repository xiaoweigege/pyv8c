#include "bridge/data.h"
#include "bridge/effects.h"
#include "bridge/observers.h"
#include "bridge/state.h"
#include <effects.h>
#include <stdexcept>
#include <vector>

namespace pyv8c::bridge {
namespace {
using v8::Context;
using v8::Local;
using v8::Map;
using v8::Object;
using v8::String;
using v8::Value;

Local<String> StringKey(v8::Isolate* vm, const char* name) {
  return String::NewFromUtf8(vm, name, v8::NewStringType::kInternalized).ToLocalChecked();
}
Local<v8::Private> Key(v8::Isolate* vm, const char* name) {
  return v8::Private::ForApi(vm, StringKey(vm, name));
}
void TypeError(v8::Isolate* vm, const char* reason) {
  vm->ThrowException(v8::Exception::TypeError(StringKey(vm, reason)));
}

}  // namespace

// An ordinary WindowProxy has no spare embedder field. Its private wrapper
// shares the normal weak lifetime protocol; no process-global callback roots.
std::uint64_t GlobalId(State& state, Local<Context> ctx) {
  auto* vm = state.vm;
  auto key = Key(vm, "pyv8c.global-owner");
  Local<Value> value;
  if (!ctx->Global()->GetPrivate(ctx, key).ToLocal(&value)) return 0;
  if (value->IsObject()) return state.Unwrap(value.As<Object>());
  auto type = v8::ObjectTemplate::New(vm);
  type->SetInternalFieldCount(2);
  Local<Object> wrapper;
  if (!type->NewInstance(ctx).ToLocal(&wrapper)) return 0;
  auto id = bindings_global(state.session);
  state.Bind(wrapper, id);
  wrapper->SetInternalField(1, ctx->Global());
  return ctx->Global()->SetPrivate(ctx, key, wrapper).FromMaybe(false) ? id : 0;
}

namespace {
Local<Object> Target(State& state, std::uint64_t id) {
  auto obj = state.Lookup(id);
  if (obj.IsEmpty()) return {};
  if (state.wrappers.at(id)->brand == absent && obj->InternalFieldCount() == 2)
    return obj->GetInternalField(1).As<Value>().As<Object>();
  return obj;
}

// A cycle through a listener closure is visible to V8 and may be collected.
Local<Map> Callbacks(Local<Context> ctx, Local<Object> receiver) {
  auto* vm = v8::Isolate::GetCurrent();
  auto key = Key(vm, "pyv8c.callbacks");
  Local<Value> value;
  if (!receiver->GetPrivate(ctx, key).ToLocal(&value)) return {};
  if (value->IsMap()) return value.As<Map>();
  auto map = Map::New(vm);
  if (!receiver->SetPrivate(ctx, key, map).FromMaybe(false)) return {};
  return map;
}

bool Release(Local<Context> ctx, Local<Map> map, Local<Value> callback, Local<Value> id) {
  return map->Delete(ctx, id).FromMaybe(false) && map->Delete(ctx, callback).FromMaybe(false);
}

// Consume an IDL sequence once, including non-array iterables. Length-prefix
// each DOMString so neither an empty filter nor embedded NULs lose information.
bool ReadStrings(Local<Context> ctx, Local<Value> value, std::vector<std::uint16_t>& text) {
  auto* vm = v8::Isolate::GetCurrent();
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

bool Options(State& state, Local<Value> value, const Slot& spec, EffectArgs& args,
             std::vector<std::uint16_t>& text, Local<Value>& retained) {
  auto* vm = state.vm;
  const auto ctx = vm->GetCurrentContext();
  if (!value->IsNullOrUndefined() && !value->IsObject()) {
    if (spec.input == ShapeIn::CallbackOptions) {
      args.bits = value->BooleanValue(vm);
      return true;
    }
    TypeError(vm, "Expected a dictionary");
    return false;
  }
  Id mask = 1;
  for (const auto& field : std::span(state.view.parameters + spec.first, spec.count)) {
    Local<Value> item = v8::Undefined(vm);
    if (value->IsObject() && !value.As<Object>()->Get(ctx, state.Text(field.name)).ToLocal(&item)) return false;
    if (field.kind == Parameter::AnyNull) {
      retained = item->IsUndefined() ? Local<Value>(v8::Null(vm)) : item;
    } else if (!item->IsUndefined()) {
      args.present |= mask;
      switch (field.kind) {
        case Parameter::Boolean:
          if (item->BooleanValue(vm)) args.bits |= mask;
          break;
        case Parameter::Sequence:
          if (!ReadStrings(ctx, item, text)) return false;
          break;
        case Parameter::Native:
          if (!item->IsObject() || !bindings_is_native(state.session, state.Unwrap(item.As<Object>()), field.reserved_field)) {
            TypeError(vm, "Invalid dictionary member type");
            return false;
          }
          break;
        default: throw std::logic_error("Invalid callback option");
      }
    }
    mask <<= 1;
  }
  return true;
}

// Complete the Rust dispatch even if lookup, callback execution or JS
// termination unwinds the current invocation. This path never enters V8.
struct ActiveCall {
  Session* session;
  const EffectArgs& args;
  ~ActiveCall() {
    Effect ignored{};
    if (session) bindings_resume(session, args.receiver, args.argument, true, &ignored);
  }
};

void CallListener(v8::Isolate* vm, Local<Context> ctx, Local<Value> callback, Local<Object> current,
                  Local<Object> argument) {
  Local<Value> self = current;
  if (!callback->IsFunction()) {
    self = callback;
    if (!self.As<Object>()->Get(ctx, StringKey(vm, "handleEvent")).ToLocal(&callback)) return;
  }
  if (!callback->IsFunction()) return TypeError(vm, "Expected a callable callback member");
  Local<Value> argv[]{argument};
  Local<Value> ignored;
  if (!callback.As<v8::Function>()->Call(ctx, self, 1, argv).ToLocal(&ignored)) return;
}

void Dispatch(State& state, Local<Object> receiver, Local<Object> argument, const EffectArgs& args,
              bool& accepted, bool top_level = false) {
  ActiveCall guard{state.session, args};
  auto* vm = state.vm;
  const auto ctx = vm->GetCurrentContext();
  ServiceReply links{};
  const std::uint64_t* ids = nullptr;
  std::size_t count = 0;
  if (!bindings_event_path(state.session, args.argument, &ids, &count, &links) ||
      !state.LinkObjects(ctx, receiver, links)) return;
  // Stay rooted across reentrant moves and GC. Only the target remains
  // reachable through the event after dispatch, never the whole old path.
  v8::LocalVector<Object> path(vm);
  for (auto id : std::span(ids, count)) {
    auto object = Target(state, id);
    if (object.IsEmpty()) throw std::logic_error("Missing event target");
    path.push_back(object);
  }
  if (!argument->SetPrivate(ctx, Key(vm, "pyv8c.association"), receiver).FromMaybe(false)) return;
  while (!vm->IsExecutionTerminating()) {
    v8::HandleScope handles(vm);
    Effect step{};
    if (!bindings_resume(state.session, args.receiver, args.argument, false, &step))
      throw std::logic_error("invalid callback state");
    if (step.kind == Effect::Boolean) {
      guard.session = nullptr;
      accepted = step.value != 0;
      return;
    }
    if (step.kind != Effect::Invoke) throw std::logic_error("unexpected callback action");
    if (step.length >= path.size()) throw std::logic_error("Invalid event path index");
    auto current = path[step.length];
    const auto map = Callbacks(ctx, current);
    const auto key = v8::BigInt::NewFromUnsigned(vm, step.value);
    Local<Value> callback;
    if (map.IsEmpty() || !map->Get(ctx, key).ToLocal(&callback)) return;
    if (!callback->IsObject()) throw std::logic_error("missing callback handle");
    if (step.release && !Release(ctx, map, callback, key)) return;
    v8::TryCatch errors(vm);
    errors.SetVerbose(true);
    CallListener(vm, ctx, callback, current, argument);
    // Rust selects callback boundaries. No new JS may run on a nested
    // entry or during termination, even if an earlier listener threw.
    if (step.checkpoint && top_level && !errors.HasTerminated() && !vm->IsExecutionTerminating()) {
      if (errors.HasCaught()) errors.Reset();
      ctx->GetMicrotaskQueue()->PerformCheckpoint(vm);
    }
    if (errors.HasTerminated()) {
      errors.ReThrow();
      return;
    }
  }
}
}  // namespace

bool DispatchLifecycle(Local<Context> ctx, bool window, const char* name, bool bubbles, bool top_level) {
  auto data = ctx->GetEmbedderData(State::kState);
  auto& state = *static_cast<State*>(data.As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault));
  auto target = window ? ctx->Global() : ctx->GetEmbedderData(State::kBrands + state.view.count).As<Object>();
  EffectArgs args{};
  args.receiver = window ? GlobalId(state, ctx) : state.Unwrap(target);
  Effect output{};
  if (!bindings_lifecycle(state.session, args.receiver, name, bubbles, &output)) return false;
  args.argument = output.value;
  auto event = state.Wrap(ctx, static_cast<Id>(output.length), args.argument);
  if (event.IsEmpty()) return false;
  bool accepted = false;
  Dispatch(state, target, event, args, accepted, top_level);
  return accepted && !state.vm->IsExecutionTerminating();
}

void ExecuteEffect(State& state, Id slot, const Info& info) {
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  const auto receiver = info.This();
  const bool global = receiver == ctx->Global();
  EffectArgs args{};
  args.receiver = global ? GlobalId(state, ctx) : state.Unwrap(receiver);
  const auto& spec = state.view.slots[slot];
  if (!info.IsConstructCall() && !bindings_receiver(state.session, slot, args.receiver, global))
    return TypeError(vm, "Illegal invocation");
  if (static_cast<Id>(info.Length()) < spec.required) return TypeError(vm, "Missing argument");
  std::vector<std::uint16_t> text;
  auto append = [&](Local<Value> input) {
    Local<String> value;
    if (!input->ToString(ctx).ToLocal(&value)) return false;
    const auto offset = text.size();
    text.resize(offset + value->Length());
    if (value->Length()) value->Write(vm, 0, value->Length(), text.data() + offset);
    return true;
  };
  Local<Map> callbacks;
  Local<Value> timer;
  Local<Value> retained;
  switch (spec.input) {
    case ShapeIn::Flag:
      args.bits = info[0]->BooleanValue(vm);
      break;
    case ShapeIn::RealmFunction:
      args.argument = state.RealmId(ctx);
      if (!info[0]->IsFunction()) return TypeError(vm, "Expected a function");
      break;
    case ShapeIn::NodeOptions:
      if (info[0]->IsObject()) args.argument = state.Unwrap(info[0].As<Object>());
      if (!args.argument || !bindings_is_node(state.session, args.argument))
        return TypeError(vm, "Expected a Node");
      if (!Options(state, info[1], spec, args, text, retained)) return;
      break;
    case ShapeIn::Timer:
    case ShapeIn::TimerId: {
      const bool creating = spec.input == ShapeIn::Timer;
      if (creating) {
        if (info[0]->IsFunction()) {
          v8::LocalVector<Value> values(vm);
          values.push_back(info[0]);
          for (int i = 2; i < info.Length(); ++i) values.push_back(info[i]);
          timer = v8::Array::New(vm, values.data(), values.size());
          args.present = 1;
        } else {
          Local<String> source;
          if (!info[0]->ToString(ctx).ToLocal(&source)) return;
          args.present = source->Length() != 0;
          timer = source;
        }
      }
      const auto delay_or_id = info[creating ? 1 : 0]->Int32Value(ctx);
      if (delay_or_id.IsNothing()) return;
      args.bits = static_cast<Id>(delay_or_id.FromJust());
      args.argument = state.RealmId(ctx);
      break;
    }
    case ShapeIn::TextOptions:
    case ShapeIn::CallbackOptions: {
      if (!append(info[0])) return;
      const bool listener = spec.input == ShapeIn::CallbackOptions;
      if (listener && !info[1]->IsNullOrUndefined() && !info[1]->IsObject())
        return TypeError(vm, "Expected a listener object");
      if (!Options(state, info[listener ? 2 : 1], spec, args, text, retained)) return;
      if (listener) args.present = 0;  // Callback presence is independent of option flags.
      // Option getters can reenter registration. Resolve identity last.
      if (listener && info[1]->IsObject()) {
        callbacks = Callbacks(ctx, receiver);
        Local<Value> id;
        if (callbacks.IsEmpty() || !callbacks->Get(ctx, info[1]).ToLocal(&id)) return;
        args.present = 1;
        if (id->IsBigInt()) args.callback = id.As<v8::BigInt>()->Uint64Value();
      }
      break;
    }
    case ShapeIn::Wrapped:
      if (info[0]->IsObject()) args.argument = state.Unwrap(info[0].As<Object>());
      if (!args.argument) return TypeError(vm, "Expected a native object");
      break;
    case ShapeIn::Function:
      if (!info[0]->IsFunction()) return TypeError(vm, "Expected a function");
      break;
    case ShapeIn::Empty:
      break;
    default:
      return TypeError(vm, "Unsupported input");
  }
  args.text = text.data();
  args.length = text.size();
  Effect output{};
  if (!bindings_effect(state.session, slot, &args, &output)) return TypeError(vm, "Invalid argument");
  switch (output.kind) {
    case Effect::Undefined:
      return;
    case Effect::Integer:
      return info.GetReturnValue().Set(static_cast<Id>(output.value));
    case Effect::Boolean:
      return info.GetReturnValue().Set(output.value != 0);
    case Effect::Text: {
      Local<String> result;
      if (output.length == 0) return info.GetReturnValue().SetEmptyString();
      if (String::NewFromTwoByte(vm, static_cast<const std::uint16_t*>(output.data),
                                v8::NewStringType::kNormal, static_cast<int>(output.length))
              .ToLocal(&result))
        info.GetReturnValue().Set(result);
      return;
    }
    case Effect::Observer:
    case Effect::Watch:
    case Effect::Disconnect:
    case Effect::Take:
      return ApplyObserver(state, info, output);
    case Effect::Bind:
      state.Bind(receiver, output.value, state.view.slots[slot].owner);
      if (!retained.IsEmpty()) receiver->SetInternalField(1, retained);
      return;
    case Effect::Detail:
      return info.GetReturnValue().Set(receiver->GetInternalField(1).As<Value>());
    case Effect::Release:
      Release(ctx, callbacks, info[1], v8::BigInt::NewFromUnsigned(vm, output.value));
      return;
    case Effect::Retain: {
      auto id = v8::BigInt::NewFromUnsigned(vm, output.value);
      if (callbacks->Set(ctx, id, info[1]).IsEmpty()) return;
      if (callbacks->Set(ctx, info[1], id).IsEmpty()) return;
      return;
    }
    case Effect::Associate: {
      bool accepted = false;
      Dispatch(state, receiver, info[0].As<Object>(), args, accepted);
      if (!vm->IsExecutionTerminating()) info.GetReturnValue().Set(accepted);
      return;
    }
    case Effect::Reference: {
      auto obj = Target(state, output.value);
      if (obj.IsEmpty()) return info.GetReturnValue().SetNull();
      return info.GetReturnValue().Set(obj);
    }
    case Effect::Sequence: {
      const std::uint64_t* ids = nullptr;
      std::size_t count = 0;
      if (!bindings_event_path(state.session, output.value, &ids, &count, nullptr)) return;
      v8::LocalVector<Value> path(vm);
      for (auto id : std::span(ids, count)) {
        auto obj = Target(state, id);
        if (obj.IsEmpty()) throw std::logic_error("Missing event path entry");
        path.push_back(obj);
      }
      return info.GetReturnValue().Set(v8::Array::New(vm, path.data(), path.size()));
    }
    case Effect::Throw: {
      auto exception = state.Wrap(ctx, static_cast<Id>(output.length), output.value);
      if (!exception.IsEmpty()) vm->ThrowException(exception);
      return;
    }
    case Effect::Schedule:
    case Effect::Cancel: {
      const auto key = state.TimerKey();
      const auto value = ctx->GetEmbedderData(key);
      auto table = value->IsMap() ? value.As<Map>() : Map::New(vm);
      const auto id = v8::Integer::NewFromUnsigned(vm, static_cast<Id>(output.value));
      if (output.kind == Effect::Cancel) {
        // The current callback is already held by RunTask's local scope.
        if (table->Delete(ctx, id).IsNothing()) return;
        return;
      }
      if (!value->IsMap()) ctx->SetEmbedderData(key, table);
      if (table->Set(ctx, id, timer).IsEmpty()) {
        bindings_discard_timer(state.session, state.RealmId(ctx), static_cast<Id>(output.value));
        return;
      }
      return info.GetReturnValue().Set(id);
    }
    case Effect::Enqueue:
      return ctx->GetMicrotaskQueue()->EnqueueMicrotask(vm, info[0].As<v8::Function>());
    default:
      throw std::logic_error("unexpected effect response");
  }
}
}  // namespace pyv8c::bridge
