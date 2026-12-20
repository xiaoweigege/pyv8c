#include "bridge/state.h"
#include <stdexcept>

namespace pyv8c {
void Bindings::Override(const char* interface_name, const char* key, const char* kind, const char* fixed,
                        Fn callback, void* data) {
  if ((!fixed) == (!callback)) throw std::invalid_argument("Provide one override target");
  auto id = bridge::bindings_override(state_->session, interface_name, key, kind, fixed);
  if (id == bridge::absent || !state_->overrides.try_emplace(id, fixed ? fixed : "", callback, data).second)
    throw std::invalid_argument("Invalid or duplicate Web API override");
}

namespace bridge {
void State::InvokeOverride(Id slot, const Override& entry, const Info& info) {
  auto ctx = vm->GetCurrentContext();
  auto receiver = info.This();
  if (!bindings_override_receiver(session, slot, Unwrap(receiver), receiver == ctx->Global())) {
    vm->ThrowException(v8::Exception::TypeError(v8::String::NewFromUtf8Literal(vm, "Illegal invocation")));
    return;
  }
  std::string buffer;
  int status = 0;
  if (entry.callback) {
    auto args = v8::Array::New(vm, info.Length());
    for (int i = 0; i < info.Length(); ++i)
      if (!args->CreateDataProperty(ctx, i, info[i]).FromMaybe(false)) return;
    v8::Local<v8::String> encoded;
    if (!v8::JSON::Stringify(ctx, args).ToLocal(&encoded)) return;
    v8::String::Utf8Value input(vm, encoded);
    if (!*input) throw std::bad_alloc();
    status = entry.callback(
        entry.data, *input, input.length(),
        [](void* out, const char* bytes, size_t count) {
          static_cast<std::string*>(out)->assign(bytes, count);
        },
        &buffer);
    if (vm->IsExecutionTerminating()) return;
  }
  const auto& bytes = entry.callback ? buffer : entry.fixed;
  v8::Local<v8::String> result;
  if (bytes.size() > v8::String::kMaxLength) throw std::length_error("Result too large");
  if (!v8::String::NewFromUtf8(vm, bytes.data(), v8::NewStringType::kNormal, static_cast<int>(bytes.size()))
           .ToLocal(&result))
    return;
  v8::Local<v8::Value> value;
  if (status)
    value = v8::Exception::Error(result);
  else if (!v8::JSON::Parse(ctx, result).ToLocal(&value))
    return;
  if (view.slots[slot].route == Route::Rejected) {
    v8::Local<v8::Promise::Resolver> resolver;
    if (!v8::Promise::Resolver::New(ctx).ToLocal(&resolver)) return;
    const auto settled = status ? resolver->Reject(ctx, value) : resolver->Resolve(ctx, value);
    if (settled.FromMaybe(false)) info.GetReturnValue().Set(resolver->GetPromise());
  } else if (status)
    vm->ThrowException(value);
  else
    info.GetReturnValue().Set(value);
}
}  // namespace bridge
}  // namespace pyv8c
