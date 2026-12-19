#include "probe_abi.h"
#include "support/counter_session.h"

#include <cstdlib>
#include <iostream>
#include <stdexcept>

namespace {
constexpr v8::EmbedderDataTypeTag kSessionTag = 2;
constexpr v8::EmbedderDataTypeTag kWrapperTag = 1;
void Throw(v8::Isolate* isolate, const char* message, bool type_error = false) {
  auto text = v8::String::NewFromUtf8(isolate, message).ToLocalChecked();
  isolate->ThrowException(type_error ? v8::Exception::TypeError(text)
                                     : v8::Exception::Error(text));
}
}

CounterSession::CounterSession(V8Runtime& host)
    : host_(&host), isolate_(host.isolate()), runtime_(host.AttachSession()) {
  if (!runtime_) throw std::runtime_error("cannot attach to closed or foreign V8Runtime");
}

CounterSession::~CounterSession() {
  // An owner violation must never turn into a cross-thread V8 cleanup.
  if (!IsOwner() || !Close()) std::terminate();
  host_->DetachSession();
}

bool CounterSession::IsOwner() const {
  return owner_ == std::this_thread::get_id();
}

bool CounterSession::Install(v8::Local<v8::Context> context) {
  if (!IsOwner() || closed_) return false;
  if (!host_->FindRealm(context)) return false;
  if (callback_data_.IsEmpty()) {
    auto shape = v8::ObjectTemplate::New(isolate_);
    shape->SetInternalFieldCount(1);
    v8::Local<v8::Object> data;
    if (!shape->NewInstance(context).ToLocal(&data)) return false;
    data->SetAlignedPointerInInternalField(0, this, kSessionTag);
    callback_data_.Reset(isolate_, data);
  }
  auto data = callback_data_.Get(isolate_);
  v8::Local<v8::Function> function;
  return v8::Function::New(context, CreateCounter, data).ToLocal(&function) &&
         context->Global()->Set(context,
             v8::String::NewFromUtf8Literal(isolate_, "createCounter"), function)
             .FromMaybe(false);
}

bool CounterSession::Evaluate(v8::Local<v8::Context> context, const char* source,
                             const std::string& expected) {
  // Check before entering V8, including before reading a Local handle.
  if (!IsOwner() || closed_) return false;
  if (!host_->FindRealm(context)) return false;
  const auto result = host_->Evaluate(context, source);
  if (result.state != ExecutionState::Completed || result.value != expected) {
    std::cerr << "evaluation mismatch: status=" << result.status << " value=" << result.value
              << " error=" << result.error << " expected=" << expected << '\n';
    return false;
  }
  return true;
}

bool CounterSession::Stats(CounterStats* result) const {
  return IsOwner() && pyv8c_runtime_stats(runtime_, result) == 0;
}

bool CounterSession::Close() {
  if (!IsOwner()) return false;
  if (closed_) return !release_failed_;
  if (!host_->IsEntered()) return false;
  v8::HandleScope handles(isolate_);
  closed_ = true;
  if (!callback_data_.IsEmpty()) {
    callback_data_.Get(isolate_)->SetAlignedPointerInInternalField(0, nullptr, kSessionTag);
    callback_data_.Reset();
  }
  for (auto& [key, wrapper] : wrappers_) {
    auto object = wrapper->object.Get(isolate_);
    wrapper->object.ClearWeak();
    object->SetAlignedPointerInInternalField(0, nullptr, kWrapperTag);
    wrapper->object.Reset();
    if (pyv8c_runtime_counter_release(runtime_, wrapper->id) != 0) {
      release_failed_ = true;
    }
  }
  wrappers_.clear();
  return !release_failed_;
}

void CounterSession::CreateCounter(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  auto* session = static_cast<CounterSession*>(info.Data().As<v8::Object>()->GetAlignedPointerFromInternalField(0, kSessionTag));
  if (!session || !session->IsOwner() || session->closed_ ||
      !session->host_->FindRealm(isolate->GetCurrentContext())) {
    Throw(isolate, "native session is closed");
    return;
  }
  if (info.Length() != 1 || !info[0]->IsInt32()) {
    Throw(isolate, "createCounter expects one int32", true);
    return;
  }
  // Prepare V8 objects before committing a Rust allocation.
  auto context = isolate->GetCurrentContext();
  auto object_template = v8::ObjectTemplate::New(isolate);
  object_template->SetInternalFieldCount(1);
  object_template->Set(isolate, "read", v8::FunctionTemplate::New(isolate, ReadCounter, info.Data()));
  v8::Local<v8::Object> object;
  if (!object_template->NewInstance(context).ToLocal(&object)) return;
  try {
    auto wrapper = std::make_unique<Wrapper>();
    wrapper->session = session;
    wrapper->id = 0;
    auto* key = wrapper.get();
    auto [entry, inserted] = session->wrappers_.emplace(key, std::move(wrapper));
    if (pyv8c_runtime_counter_create(session->runtime_, info[0].As<v8::Int32>()->Value(),
                                    &key->id) != 0) {
      session->wrappers_.erase(entry);
      Throw(isolate, "Rust counter creation failed");
      return;
    }
    object->SetAlignedPointerInInternalField(0, key, kWrapperTag);
    key->object.Reset(isolate, object);
    key->object.SetWeak(key, Collect, v8::WeakCallbackType::kParameter);
    info.GetReturnValue().Set(object);
  } catch (const std::bad_alloc&) {
    Throw(isolate, "native wrapper allocation failed");
  }
}

void CounterSession::ReadCounter(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  auto* session = static_cast<CounterSession*>(info.Data().As<v8::Object>()->GetAlignedPointerFromInternalField(0, kSessionTag));
  if (!session || !session->IsOwner() || session->closed_ ||
      !session->host_->FindRealm(isolate->GetCurrentContext())) {
    Throw(isolate, "native session is closed");
    return;
  }
  if (info.This()->InternalFieldCount() != 1) {
    Throw(isolate, "invalid native receiver", true);
    return;
  }
  auto* wrapper = static_cast<Wrapper*>(info.This()->GetAlignedPointerFromInternalField(0, kWrapperTag));
  if (!session->wrappers_.contains(wrapper)) {
    Throw(isolate, "invalid native receiver", true);
    return;
  }
  std::int32_t value = 0;
  if (pyv8c_runtime_counter_read(session->runtime_, wrapper->id, &value) != 0) {
    Throw(isolate, "Rust counter read failed");
    return;
  }
  info.GetReturnValue().Set(value);
}

void CounterSession::Collect(const v8::WeakCallbackInfo<Wrapper>& info) {
  auto* wrapper = info.GetParameter();
  auto* session = wrapper->session;
  wrapper->object.Reset();
  if (pyv8c_runtime_counter_release(session->runtime_, wrapper->id) != 0) {
    session->release_failed_ = true;
  }
  session->wrappers_.erase(wrapper);
}
