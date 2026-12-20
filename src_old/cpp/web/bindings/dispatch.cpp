#include "idl/receiver.h"
#include <type_traits>
#include "idl/window_context.h"
#include "web/web_session.h"
#include "web/bindings/conversions.h"
#include <stdexcept>

using namespace webv8;

v8::Local<v8::Object> WebSession::SessionData() {
  auto shape = v8::ObjectTemplate::New(isolate_);
  shape->SetInternalFieldCount(3);
  auto object = shape->NewInstance(isolate_->GetCurrentContext()).ToLocalChecked();
  object->SetAlignedPointerInInternalField(0, this, kWebSessionTag);
  auto data = std::make_unique<CallbackData>();
  auto* key = data.get();
  data->session = this;
  data->object.Reset(isolate_, object);
  callback_data_.emplace(key, std::move(data));
  key->object.SetWeak(key, CollectData, v8::WeakCallbackType::kParameter);
  return object;
}
void WebSession::CollectData(const v8::WeakCallbackInfo<CallbackData>& info) {
  auto* data = info.GetParameter();
  data->object.Reset();
  data->session->callback_data_.erase(data);
}
v8::Local<v8::Object> WebSession::Data(BindingOp op) {
  auto object = SessionData();
  object->SetInternalField(1, v8::Integer::NewFromUnsigned(isolate_, static_cast<std::uint32_t>(op)));
  return object;
}
WebSession* WebSession::ActiveSession(v8::Local<v8::Context> context) {
  auto data = context->GetEmbedderData(window_plan::ContextSlotIndex(window_plan::ContextSlot::WebSession));
  if (!data->IsObject()) return nullptr;
  auto* session =
      static_cast<WebSession*>(data.As<v8::Object>()->GetAlignedPointerFromInternalField(0, kWebSessionTag));
  return session && !session->closed_ && session->host_->FindRealm(context) ? session : nullptr;
}

using idl_abi::AdapterKind;

// Each template is selected once at installation. The session token remains valid
// for retained same-agent wrappers until Close clears its native pointer.
template <auto invoke>
void WebSession::Dispatch(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto data = info.Data().As<v8::Object>();
  auto* s = static_cast<WebSession*>(data->GetAlignedPointerFromInternalField(0, kWebSessionTag));
  if (!s || s->closed_ || s->owner_ != std::this_thread::get_id()) {
    Error(info.GetIsolate(), "native DOM is closed", "InvalidStateError");
    return;
  }
  if (!s->host_->CanRunCallback(info.GetIsolate()->GetCurrentContext())) {
    Error(info.GetIsolate(), "document is no longer current", "InvalidStateError");
    return;
  }
  auto context = info.GetIsolate()->GetCurrentContext();
  if constexpr (!std::is_null_pointer_v<decltype(invoke)>) {
    auto receiver = data->GetInternalField(2);
    auto expected = static_cast<window_plan::Receiver>(receiver.As<v8::Int32>()->Value());
    context = window_plan::ResolveReceiver(info, expected);
    if (context.IsEmpty()) return;
  }
  v8::Context::Scope scope(context);
  auto op = static_cast<BindingOp>(data->GetInternalField(1).As<v8::Int32>()->Value());
  try {
    if constexpr (std::is_null_pointer_v<decltype(invoke)>) {
      using idl_abi::Constructor;
      const auto kind = idl_abi::ConstructorFor(op);
      switch (kind) {
        case Constructor::Event:
        case Constructor::Rejection: return ConstructEvent(info, kind == Constructor::Rejection);
        case Constructor::Resource: return s->fetches_.Invoke(op, info);
        case Constructor::Observer: return s->observers_.Invoke(op, info);
        case Constructor::DocumentFactory: {
          if (!info.IsConstructCall()) return Error(s->isolate_, "Constructor requires new");
          auto slot = window_plan::ContextSlotIndex(window_plan::ContextSlot::Document);
          const auto document = s->Unwrap(context->GetEmbedderData(slot));
          if (!document) return Error(s->isolate_, "Inactive document", "InvalidStateError");
          return s->InvokeElement(op, info, document);
        }
        case Constructor::Illegal: return Error(s->isolate_, "Illegal constructor");
      }
    } else if constexpr (std::is_same_v<decltype(invoke), decltype(&ObserverRegistry::Invoke)>) {
      (s->observers_.*invoke)(op, info);
    } else {
      const auto id = s->objects_.Unwrap(info.This(), invoke != &WebSession::InvokeElement);
      if (!id) return Error(s->isolate_, "Invalid native receiver");
      (s->*invoke)(op, info, id);
    }
  } catch (const std::exception& e) {
    Error(info.GetIsolate(), e.what());
  }
}

v8::FunctionCallback WebSession::Handler(AdapterKind kind) {
  switch (kind) {
    case AdapterKind::Resource: return ResourceBinding;
    case AdapterKind::Unused:
      return Dispatch<nullptr>;
    case AdapterKind::Observer:
      return Dispatch<&ObserverRegistry::Invoke>;
    case AdapterKind::Document:
      return Dispatch<&WebSession::InvokeDocument>;
    case AdapterKind::Frame:
      return Dispatch<&WebSession::InvokeFrame>;
    case AdapterKind::Element:
      return Dispatch<&WebSession::InvokeElement>;
    default:
      throw std::logic_error("invalid DOM adapter");
  }
}
