#include "bridge/state.h"
#include <stdexcept>
#include <optional>

namespace pyv8c::bridge {
struct Input {
  const uint16_t* data;
  size_t size;
};
struct Output {
  enum : Id { Undefined, Null, Boolean, Number, String, Object, Singleton, FrozenArray } kind;
  Id brand;
  uint64_t handle;
  double number;
  const uint16_t* data;
  size_t size;
};
static_assert(sizeof(Output) == 40 && sizeof(Input) == 16);
extern "C" {
bool bindings_mount(Session*, const char*, size_t, Output*) noexcept;
bool bindings_ready(Session*, uint64_t, size_t) noexcept;
bool bindings_environment(Session*, const char*, size_t) noexcept;
bool bindings_service(Session*, Id, uint64_t, bool, const Input*, size_t, Output*) noexcept;
}
void State::Service(Id index, const Info& info) {
  const auto ctx = vm->GetCurrentContext();
  const auto& slot = view.slots[index];
  const auto base = kBrands + view.count;
  const bool global = info.This() == ctx->Global();
  auto id = Unwrap(info.This());
  if (slot.count > 2 || slot.count > static_cast<Id>(info.Length()) ||
      !bindings_override_receiver(session, index, id, global)) {
    vm->ThrowException(
        v8::Exception::TypeError(v8::String::NewFromUtf8Literal(vm, "Invalid receiver or arguments")));
    return;
  }
  std::optional<v8::String::Value> strings[2];
  Input input[2]{};
  for (unsigned i = 0; i < slot.count; ++i) {
    v8::Local<v8::String> text;
    if (!info[i]->ToString(ctx).ToLocal(&text)) return;
    auto& str = strings[i].emplace(vm, text);
    input[i] = {*str, static_cast<size_t>(str.length())};
  }
  if (global && slot.first > 0) id = ctx->GetEmbedderData(base + slot.first)->IsObject();
  Output out{};
  if (!bindings_service(session, index, id, global, input, slot.count, &out))
    throw std::runtime_error("Service failed");
  auto result = info.GetReturnValue();
  switch (out.kind) {
    case Output::Undefined:
      return;
    case Output::Null:
      return result.SetNull();
    case Output::Boolean:
      return result.Set(out.number != 0);
    case Output::Number:
      return result.Set(out.number);
    case Output::String:
    case Output::FrozenArray: {
      v8::Local<v8::String> text;
      if (!v8::String::NewFromTwoByte(vm, out.data, v8::NewStringType::kNormal, static_cast<int>(out.size))
               .ToLocal(&text))
        return;
      if (out.kind == Output::String) return result.Set(text);
      // Immutable sequences are attached to the receiver, so a method borrowed
      // from another Realm cannot re-wrap them in the caller's Context.
      auto key = v8::Private::ForApi(vm, Text(slot.member));
      v8::Local<v8::Value> value;
      if (!info.This()->GetPrivate(ctx, key).ToLocal(&value)) return;
      if (!value->IsUndefined()) return result.Set(value);
      v8::Local<v8::Context> realm;
      if (!info.This()->GetCreationContext().ToLocal(&realm)) return;
      if (v8::JSON::Parse(realm, text).ToLocal(&value) && value->IsArray() &&
          value.As<v8::Object>()->SetIntegrityLevel(realm, v8::IntegrityLevel::kFrozen).FromMaybe(false) &&
          info.This()->SetPrivate(realm, key, value).FromMaybe(false))
        result.Set(value);
      return;
    }
    case Output::Singleton: {
      const int key = base + static_cast<int>(out.number);
      if (out.handle) {
        auto obj = Wrap(ctx, out.brand, out.handle);
        if (obj.IsEmpty()) return;
        ctx->SetEmbedderData(key, obj);
      }
      auto value = ctx->GetEmbedderData(key);
      if (!value->IsObject()) {
        vm->ThrowException(
            v8::Exception::Error(v8::String::NewFromUtf8Literal(vm, "Service is not mounted")));
        return;
      }
      return result.Set(value);
    }
    case Output::Object: {
      // Anchor a mounted object's callbacks to its own context, not the calling realm.
      v8::Local<v8::Context> realm;
      if (!info.This()->GetCreationContext().ToLocal(&realm))
        throw std::runtime_error("Object creation context has been released");
      auto obj = Wrap(realm, out.brand, out.handle);
      if (obj.IsEmpty()) return;
      auto roots = realm->GetEmbedderData(base + 3).As<v8::Set>();
      if (!roots->Add(realm, obj).IsEmpty()) result.Set(obj);
      return;
    }
  }
}
}  // namespace pyv8c::bridge

namespace pyv8c {
void Bindings::Environment(std::string_view json) {
  if (!bridge::bindings_environment(state_->session, json.data(), json.size()))
    throw std::invalid_argument("Invalid environment");
}
void Bindings::Mount(v8::Local<v8::Context> ctx, std::string_view snapshot) {
  bridge::Output out{};
  if (!bridge::bindings_mount(state_->session, snapshot.data(), snapshot.size(), &out))
    throw std::invalid_argument("Invalid document snapshot");
  auto doc = state_->Wrap(ctx, out.brand, out.handle);
  if (doc.IsEmpty()) throw std::runtime_error("Document creation failed");
  auto base = bridge::State::kBrands + state_->view.count;
  ctx->SetEmbedderData(base, doc);
  ctx->SetEmbedderData(base + 3, v8::Set::New(state_->vm));
}
void Bindings::Ready(v8::Local<v8::Context> ctx, int ready) {
  auto doc = ctx->GetEmbedderData(bridge::State::kBrands + state_->view.count);
  if (!doc->IsObject() ||
      !bridge::bindings_ready(state_->session, state_->Unwrap(doc.As<v8::Object>()), ready))
    throw std::logic_error("Invalid document transition");
}
}  // namespace pyv8c
