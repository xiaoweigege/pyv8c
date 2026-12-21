#include "bridge/state.h"
#include <trace.h>
#include <v8-debug.h>
#include <algorithm>
#include <optional>

namespace pyv8c {
bool Bindings::Trace(std::string_view command, TraceSink sink, void* data) noexcept {
  bridge::TraceControl reply{};
  if (!bindings_trace_control(state_->session, command.data(), command.size(), &reply, sink, data))
    return false;
  state_->trace_probes = reply.probes;
  state_->trace_limit = reply.max_string;
  state_->trace_filters = reply.filtered;
  return true;
}

namespace bridge {
namespace {
using namespace v8;
constexpr int kMaxArgs = 16;

struct Source {
  std::optional<String::Utf8Value> text;

  bool Select(State& state, Local<Context> ctx, TraceInput& in) {
    auto name = StackTrace::CurrentScriptNameOrSourceURL(state.vm);
    if (!name.IsEmpty() && name->Length()) {
      if (name->Length() > 16384) {
        in.flags |= 4;
      } else {
        text.emplace(state.vm, name);
        if (!**text) return false;
        in.script = **text;
        in.script_length = text->length();
      }
    }
    if ((state.trace_filters & 2) && (!in.script || !bindings_trace_select(state.session, in.slot, in.target,
                                                                           in.script, in.script_length)))
      return false;
    in.depth = state.trace_depth;
    in.generation = ctx->GetEmbedderData(state.RealmKey() + 1).As<Uint32>()->Value();
    in.realm = ctx->GetEmbedderData(state.RealmKey()).As<Uint32>()->Value();
    return true;
  }
};

// No conversions, enumeration or user accessors. All handles die with this
// callback. Only native wrappers get an identity (an existing weak handle).
struct Preview {
  State& state;
  Id& flags;
  // Keep short strings inline. Overflow blocks stay put when the vector grows.
  uint16_t small[128];
  size_t used = 0;
  std::vector<std::unique_ptr<uint16_t[]>> overflow;

  Preview(State& state, Id& flags) : state(state), flags(flags) {}

  TraceValue Receiver(Local<Object> receiver) {
    // Most receivers are native instances. Avoid the general value classifier
    // while preserving the preview for borrowed JS receivers and proxies.
    if (!receiver->IsProxy() && receiver->InternalFieldCount()) {
      if (auto id = state.Unwrap(receiver)) {
        return {TraceValue::Object, state.wrappers.at(id)->brand, id};
      }
    }
    return Read(receiver);
  }

  TraceValue Read(Local<Value> v, Local<Message> message = {}) {
    TraceValue out{};
    out.brand = absent;
    if (v.IsEmpty() || v->IsUndefined()) return out;
    Local<String> text;
    if (v->IsNull()) {
      out.type = TraceValue::Null;
    } else if (v->IsBoolean()) {
      out.type = TraceValue::Boolean;
      out.number = v->IsTrue();
    } else if (v->IsNumber()) {
      out.type = TraceValue::Number;
      out.number = v.As<Number>()->Value();
    } else if (v->IsString()) {
      out.type = TraceValue::Text;
      text = v.As<String>();
    } else if (v->IsBigInt()) {
      out.type = TraceValue::BigInt;
      bool exact = false;
      out.object = static_cast<uint64_t>(v.As<BigInt>()->Int64Value(&exact));
      if (!exact) {
        out.number = 1;
        flags |= 4;
      }
    } else if (v->IsSymbol()) {
      out.type = TraceValue::Symbol;
      auto description = v.As<Symbol>()->Description(state.vm);
      if (description->IsString()) text = description.As<String>();
    } else if (v->IsProxy()) {
      out.type = TraceValue::Proxy;
    } else if (v->IsNativeError()) {
      out.type = TraceValue::Error;
      if (!message.IsEmpty()) text = message->Get();
    } else if (v->IsFunction()) {
      out.type = TraceValue::Function;
    } else if (v->IsPromise()) {
      out.type = TraceValue::Promise;
    } else if (v->IsObject()) {
      out.type = TraceValue::Object;
      if (v == state.vm->GetCurrentContext()->Global()) {
        out.brand = state.view.window;
      } else if ((out.object = state.Unwrap(v.As<Object>())) != 0) {
        out.brand = state.wrappers.at(out.object)->brand;
      }
    } else {
      out.type = TraceValue::Unknown;
    }
    if (!text.IsEmpty()) {
      auto length = static_cast<Id>(text->Length());
      if (length > state.trace_limit) flags |= 4;
      length = std::min(length, state.trace_limit);
      uint16_t* bytes;
      if (used + length <= std::size(small)) {
        bytes = small + used;
        used += length;
      } else {
        overflow.push_back(std::make_unique_for_overwrite<uint16_t[]>(length));
        bytes = overflow.back().get();
      }
      if (length) text->Write(state.vm, 0, length, bytes);
      out.text = bytes;
      out.length = length;
    }
    return out;
  }
};

// Probe the real property table, never [[Get]] or [[HasProperty]]. Stop at
// proxies rather than invoking a trap, even for an existence check. An empty
// value means "unknown", distinct from an own data property set to undefined.
using Probe = TraceProperty;
bool Inspect(Local<Context> ctx, Local<Object> holder, Local<String> key, Probe::Kind kind,
             Local<Value>& value) {
  if (kind == Probe::Delete || kind == Probe::Define) return true;
  Local<Object> object = holder;
  for (int depth = 0; depth < 128; ++depth) {
    // Integer-indexed exotic objects can stop the search at an absent key.
    if (object->IsProxy() || object->IsModuleNamespaceObject() || object->IsTypedArray()) break;
    auto own = object->HasRealNamedProperty(ctx, key);
    if (own.IsNothing()) break;
    if (kind == Probe::Descriptor || (kind == Probe::Has && own.FromJust())) {
      value = Boolean::New(Isolate::GetCurrent(), own.FromJust());
      return true;
    }
    if (own.FromJust()) {
      if (object->HasRealNamedCallbackProperty(ctx, key).FromMaybe(true)) return false;
      if (kind == Probe::Get) return object->GetRealNamedProperty(ctx, key).ToLocal(&value);
      return true;
    }
    // Only preview own data reads. Prototype methods/accessors are already
    // observed at the binding boundary when invoked.
    if (kind == Probe::Get) return false;
    auto parent = object->GetPrototype();
    if (parent.IsEmpty() || !parent->IsObject()) {
      if (kind == Probe::Has) value = False(Isolate::GetCurrent());
      return true;
    }
    object = parent.As<Object>();
  }
  return kind == Probe::Has;
}

Local<String> StringKey(Local<Context>, Local<Name> name) {
  return name.As<String>();  // kOnlyInterceptStrings
}
Local<String> StringKey(Local<Context> ctx, uint32_t index) {
  Local<String> key;
  if (!Integer::NewFromUnsigned(Isolate::GetCurrent(), index)->ToString(ctx).ToLocal(&key)) return {};
  return key;
}

template <typename Key>
struct Handlers {
  template <typename T>
  static Intercepted Observe(Probe::Kind kind, Key raw, const PropertyCallbackInfo<T>& info,
                             Local<Value> value = {}) noexcept {
    auto* vm = info.GetIsolate();
    if (vm->IsExecutionTerminating()) return Intercepted::kNo;
    Local<Context> ctx;
    const auto holder = info.Holder();
    if (!holder->GetCreationContext().ToLocal(&ctx) || ctx->GetNumberOfEmbedderDataFields() <= State::kState)
      return Intercepted::kNo;
    auto data = ctx->GetEmbedderData(State::kState);
    if (!data->IsExternal()) return Intercepted::kNo;
    auto& state = *static_cast<State*>(data.As<External>()->Value(kExternalPointerTypeTagDefault));
    auto brand = info.Data().As<Uint32>()->Value();
    if (!state.trace_limit || state.probing || !state.trace_probes ||
        !(state.trace_probes[brand] & (1u << kind)))
      return Intercepted::kNo;

    struct Guard {
      State& state;
      ~Guard() { state.probing = false; }
    } guard{state};
    state.probing = true;
    TryCatch ignored(vm);
    Isolate::DisallowJavascriptExecutionScope no_js(
        vm, Isolate::DisallowJavascriptExecutionScope::THROW_ON_FAILURE);
    try {
      auto key = StringKey(ctx, raw);
      if (key.IsEmpty() || !Inspect(ctx, holder, key, kind, value) || ignored.HasCaught())
        return Intercepted::kNo;
      TraceInput in{};
      Source source;
      if (!source.Select(state, ctx, in)) return Intercepted::kNo;
      // Bound keys separately so value truncation cannot defeat redaction.
      const auto length = std::min(key->Length(), 4096);
      if (length != key->Length()) in.flags |= 4;
      uint16_t small[64];
      std::vector<uint16_t> large;
      if (length > 64) large.resize(length);
      auto* bytes = large.empty() ? small : large.data();
      if (length) key->Write(vm, 0, length, bytes);
      const TraceProperty property{kind, brand, bytes, static_cast<size_t>(length)};
      in.property = &property;
      Preview preview(state, in.flags);
      in.receiver = preview.Receiver(holder);
      in.receiver.brand = brand;
      if (value.IsEmpty())
        in.value.type = TraceValue::Unknown;
      else
        in.value = preview.Read(value);
      if (!ignored.HasCaught() && !vm->IsExecutionTerminating()) bindings_trace_record(state.session, &in);
    } catch (...) {
      // Never change the JS result or claim the operation.
    }
    return Intercepted::kNo;
  }

  static Intercepted Get(Key k, const PropertyCallbackInfo<Value>& info) {
    return Observe(Probe::Get, k, info);
  }
  static Intercepted Set(Key k, Local<Value> value, const PropertyCallbackInfo<Boolean>& info) {
    return Observe(Probe::Set, k, info, value);
  }
  static Intercepted Has(Key k, const PropertyCallbackInfo<Integer>& info) {
    return Observe(Probe::Has, k, info);
  }
  static Intercepted Descriptor(Key k, const PropertyCallbackInfo<Value>& info) {
    return Observe(Probe::Descriptor, k, info);
  }
  static Intercepted Delete(Key k, const PropertyCallbackInfo<Boolean>& info) {
    return Observe(Probe::Delete, k, info);
  }
  static Intercepted Define(Key k, const PropertyDescriptor& desc,
                            const PropertyCallbackInfo<Boolean>& info) {
    return Observe(Probe::Define, k, info, desc.has_value() ? desc.value() : Local<Value>{});
  }
};
}  // namespace

void State::AttachProbes(v8::Local<v8::ObjectTemplate> instance, Id brand) {
  using N = Handlers<v8::Local<v8::Name>>;
  using I = Handlers<uint32_t>;
  auto data = v8::Integer::NewFromUnsigned(vm, brand);
  instance->SetHandler(v8::NamedPropertyHandlerConfiguration(
      N::Get, N::Set, N::Has, N::Delete, nullptr, N::Define, N::Descriptor, data,
      v8::PropertyHandlerFlags::kOnlyInterceptStrings));
  instance->SetHandler(v8::IndexedPropertyHandlerConfiguration(I::Get, I::Set, I::Has, I::Delete, nullptr,
                                                               I::Define, I::Descriptor, data));
}

void State::Observe(Id index, const Info& info) {
  auto ctx = vm->GetCurrentContext();
  auto target = TraceInput::Linked;
  if (IllegalCall(index, info))
    target = TraceInput::IllegalConstructor;
  else if (auto entry = overrides.find(index); entry != overrides.end())
    target = entry->second.callback ? TraceInput::Callback : TraceInput::Fixed;
  if ((trace_filters & 1) && !bindings_trace_select(session, index, target, nullptr, 0))
    return Invoke(index, info);
  TraceInput in{};
  in.slot = index;
  in.target = target;
  Source source;
  bool selected = false;
  try {
    selected = source.Select(*this, ctx, in);
  } catch (...) {
    // A failed source preview must never skip or retry the binding.
  }
  if (!selected) return Invoke(index, info);

  v8::TryCatch caught(vm);
  {
    struct Depth {
      Id& count;
      ~Depth() { --count; }
    } depth{trace_depth};
    ++trace_depth;
    Invoke(index, info);
  }
  if (!caught.HasTerminated() && !vm->IsExecutionTerminating()) {
    // Any observer failure must leave the original result or exception intact.
    v8::TryCatch preview_errors(vm);
    try {
      in.flags |= (info.IsConstructCall() ? 1u : 0u) | (caught.HasCaught() ? 2u : 0u);
      if (info.Length() > kMaxArgs) in.flags |= 4;
      Preview preview(*this, in.flags);
      in.receiver = preview.Receiver(info.This());
      auto value = info.GetReturnValue().Get();
      if (caught.HasCaught())
        in.error = preview.Read(caught.Exception(), caught.Message());
      else if (info.IsConstructCall() && !value->IsObject())
        in.value = in.receiver;
      else
        in.value = preview.Read(value);
      TraceValue arguments[kMaxArgs];
      in.count = std::min(info.Length(), kMaxArgs);
      for (int i = 0; i < static_cast<int>(in.count); ++i) arguments[i] = preview.Read(info[i]);
      in.args = arguments;
      bindings_trace_record(session, &in);
    } catch (...) {
      // The script must never be retried if the observer runs out of storage.
    }
  }
  if (caught.HasCaught()) caught.ReThrow();
}
}  // namespace bridge
}  // namespace pyv8c
