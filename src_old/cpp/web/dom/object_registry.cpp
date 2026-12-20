#include "web/dom/object_registry.h"
#include "web/web_session.h"
#include "idl/window_context.h"
#include <stdexcept>

v8::Local<v8::Object> ObjectRegistry::Wrap(std::uint64_t id, Kind kind) {
  if (closed_) return {};
  auto* isolate = session_.isolate_;
  if (auto it = wrappers_.find(id); it != wrappers_.end()) {
    if (it->second.kind != kind) throw std::logic_error("native object wrapper kind changed");
    return it->second.object.Get(isolate);
  }

  WebSession::Reply pin(&session_, {DomOperation::RetainObject, id});
  if (!pin.Check()) return {};
  struct PinGuard {
    ObjectRegistry& registry;
    std::uint64_t id;
    ~PinGuard() { if (id) registry.Release(id); }
  } guard{*this, id};

  auto context = session_.host_->OwnedContext(pin.value.node, &session_);
  if (context.IsEmpty()) throw std::out_of_range("object Realm released");
  v8::Context::Scope scope(context);
  using namespace window_plan;
  if (pin.value.number >= static_cast<unsigned>(Receiver::Count))
    throw std::runtime_error("invalid object brand");
  const int slot = ReceiverSlot(static_cast<Receiver>(pin.value.number));
  if (slot >= context->GetNumberOfEmbedderDataFields() || !context->GetEmbedderDataV2(slot)->IsFunctionTemplate())
    throw std::runtime_error("object interface unavailable");
  auto shape = context->GetEmbedderDataV2(slot).As<v8::FunctionTemplate>();
  // NewInstance on InstanceTemplate bypasses the illegal public constructor.
  v8::Local<v8::Object> object;
  if (!shape->InstanceTemplate()->NewInstance(context).ToLocal(&object)) return {};
  if (key_.IsEmpty()) key_.Reset(isolate, v8::Private::New(isolate));
  auto token = v8::BigInt::NewFromUnsigned(isolate, id);
  if (!object->SetPrivate(context, key_.Get(isolate), token).FromMaybe(false)) return {};

  auto [it, inserted] = wrappers_.try_emplace(id, this, id, kind, v8::Global<v8::Object>(isolate, object));
  if (!inserted) return it->second.object.Get(isolate);
  it->second.object.SetWeak(&it->second, Collect, v8::WeakCallbackType::kParameter);
  guard.id = 0;
  return object;
}

std::uint64_t ObjectRegistry::Unwrap(v8::Local<v8::Value> value, bool node_only) const {
  if (key_.IsEmpty() || value.IsEmpty() || !value->IsObject() || value->IsProxy()) return 0;
  auto object = value.As<v8::Object>();
  if (object->InternalFieldCount() != 1) return 0;
  // Never interpret an arbitrary embedder field as a native pointer. The key
  // is local to this session. Even an object clone must match by identity.
  auto* isolate = session_.isolate_;
  v8::Local<v8::Value> token;
  if (!object->GetPrivate(isolate->GetCurrentContext(), key_.Get(isolate)).ToLocal(&token) ||
      !token->IsBigInt()) return 0;
  const auto id = token.As<v8::BigInt>()->Uint64Value();
  auto it = wrappers_.find(id);
  return it != wrappers_.end() && (!node_only || it->second.kind == Kind::Node) &&
         it->second.object == object ? id : 0;
}

void ObjectRegistry::Release(std::uint64_t id) {
  WebSession::Reply release(&session_, {DomOperation::ReleaseObject, id});
  if (release.status) session_.release_failed_ = true;
}

void ObjectRegistry::Collect(const v8::WeakCallbackInfo<Wrapper>& info) {
  auto* wrapper = info.GetParameter();
  auto& registry = *wrapper->registry;
  const auto id = wrapper->id;
  wrapper->object.Reset();
  registry.wrappers_.erase(id);
  registry.Release(id);
  registry.session_.events_.ReleaseRetired();
}

void ObjectRegistry::Close() {
  if (closed_) return;
  closed_ = true;
  key_.Reset();
  for (auto& [id, wrapper] : wrappers_) {
    wrapper.object.Reset();
    Release(id);
  }
  wrappers_.clear();
}
