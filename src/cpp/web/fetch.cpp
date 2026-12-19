#include "web_state_abi.h"
#include "web/bindings/instance_state.h"
#include "web/web_session.h"
#include "web/bindings/adapters.h"
#include "web/bindings/conversions.h"
#include "idl/receiver.h"
#include "idl/window_context.h"
#include <cstring>
#include <stdexcept>

using namespace webv8;
using namespace window_plan;

using Signal = InstanceState<SignalState, pyv8c_signal_drop>;
using Response = InstanceState<ResponseState, pyv8c_response_drop>;
namespace {
std::uint64_t FetchCall(Runtime* runtime, FetchOp op, std::uint64_t key=0, std::uint64_t realm=0, std::uint64_t signal=0) {
  std::uint64_t result = 0;
  if (pyv8c_fetch_state(runtime,op,key,realm,signal,&result)) throw std::runtime_error("Fetch state unavailable");
  return result;
}
v8::Local<v8::Private> Slot(v8::Isolate* isolate, const char* name) {
  return v8::Private::ForApi(isolate, String(isolate, name));
}
bool Set(v8::Isolate* isolate, v8::Local<v8::Context> context, v8::Local<v8::Object> object,
         const char* name, v8::Local<v8::Value> value) {
  return object->SetPrivate(context, Slot(isolate, name), value).FromMaybe(false);
}
bool Get(v8::Isolate* isolate, v8::Local<v8::Context> context, v8::Local<v8::Object> object,
         const char* name, v8::Local<v8::Value>* value) {
  return object->GetPrivate(context, Slot(isolate, name)).ToLocal(value);
}
std::string Utf8(v8::Isolate* isolate, v8::Local<v8::String> value) {
  v8::String::Utf8Value bytes(isolate, value);
  return bytes.length() ? std::string(*bytes, static_cast<std::size_t>(bytes.length())) : std::string();
}
v8::Local<v8::String> V8String(v8::Isolate* isolate, std::string_view value) {
  if (value.empty()) return v8::String::Empty(isolate);
  return v8::String::NewFromUtf8(isolate, value.data(), v8::NewStringType::kNormal,
                                 static_cast<int>(value.size())).ToLocalChecked();
}
v8::Local<v8::Value> AbortError(v8::Isolate* isolate) {
  auto error = v8::Exception::Error(String(isolate, "The operation was aborted"));
  Put(isolate, error.As<v8::Object>(), "name", String(isolate, "AbortError"));
  return error;
}

bool Instance(v8::Local<v8::Context> context, Receiver receiver, v8::Local<v8::Object>* out) {
  const int slot = ReceiverSlot(receiver);
  if (context->GetNumberOfEmbedderDataFields() <= slot) return false;
  auto shape = context->GetEmbedderDataV2(slot);
  return shape->IsFunctionTemplate() &&
      shape.As<v8::FunctionTemplate>()->InstanceTemplate()->NewInstance(context).ToLocal(out);
}
}

void FetchRegistry::Finish(std::uint64_t key, v8::Local<v8::Value> reason) {
  std::uint64_t outcome = 0;
  if (pyv8c_fetch_state(session_.runtime_, FetchOp::Settle, key, 0, !reason.IsEmpty(), &outcome)) {
    session_.release_failed_ = true;
    pending_.erase(key);
    return;
  }
  auto entry = pending_.extract(key);
  if (!entry) return;
  auto& state = *entry.mapped();
  const auto action = static_cast<FetchResult>(outcome);
  if (action == FetchResult::Missing) return;
  auto context = state.context.Get(session_.isolate_);
  v8::Context::Scope scope(context);
  auto resolver = state.resolver.Get(session_.isolate_);
  if (action == FetchResult::Abort) {
    session_.resources_.Cancel(key);
    resolver->Reject(context, reason).FromMaybe(false);
  } else if (action == FetchResult::Reject) {
    resolver->Reject(context, v8::Exception::TypeError(String(session_.isolate_, "Failed to fetch"))).FromMaybe(false);
  } else {
    resolver->Resolve(context, state.result.Get(session_.isolate_)).FromMaybe(false);
  }
}

void FetchRegistry::Close() {
  Cancel(0);
  pending_.clear();
}

void FetchRegistry::Cancel(std::uint64_t realm) {
  while (!pending_.empty()) {
    std::uint64_t key = 0;
    if (pyv8c_fetch_state(session_.runtime_, FetchOp::Match, 0, realm, 0, &key)) { session_.release_failed_ = true; break; }
    if (!key) break;
    auto it = pending_.find(key);
    if (it == pending_.end()) { session_.release_failed_ = true; break; }
    v8::Context::Scope scope(it->second->context.Get(session_.isolate_));
    Finish(key, AbortError(session_.isolate_));
  }
}

// Use the scheduler's script boundary for thenable lookup and the Agent checkpoint.
void FetchRegistry::Deliver(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto session = WebSession::ActiveSession(info.GetIsolate()->GetCurrentContext());
  if (session) session->fetches_.Finish(info.Data().As<v8::BigInt>()->Uint64Value());
}

void ResourceBinding(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  const auto& member = CallbackMember(info);
  const auto op = CallbackOperation(info, member);
  auto invoke = [&] {
    auto context = ResolveReceiver(info, member.receiver);
    if (context.IsEmpty()) return;
    auto* session = WebSession::ActiveSession(context);
    if (!session) return Error(isolate, "resource context is closed", "InvalidStateError");
    v8::Context::Scope scope(context);
    try { session->fetches_.Invoke(op, info); }
    catch (const std::exception& e) { Error(isolate, e.what(), "InvalidStateError"); }
  };
  // Body methods reject receiver and conversion errors in the calling Realm.
  if (op == BindingOp::ResponseText || op == BindingOp::ResponseJson)
    return PromiseResult(info, invoke);
  invoke();
}

void FetchRegistry::Invoke(BindingOp op, const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = session_.isolate_;
  auto context = isolate->GetCurrentContext();
  auto target = info.This();
  v8::Local<v8::Value> value;
  auto result = info.GetReturnValue();
  if (op == BindingOp::ControllerConstructor) {
    if (!info.IsConstructCall()) return Error(isolate, "AbortController requires new");
    v8::Local<v8::Object> signal;
    if (!Instance(context, Receiver::AbortSignal, &signal) ||
        !Set(isolate, context, signal, "abort.state", Signal::Own(isolate, pyv8c_signal_new(FetchCall(session_.runtime_, FetchOp::Signal)))) ||
        !Set(isolate, context, signal, "abort.reason", v8::Undefined(isolate)) ||
        !Set(isolate, context, target, "abort.signal", signal))
      return Error(isolate, "Cannot initialize AbortSignal");
    return;
  }
  if (op == BindingOp::SignalAborted || op == BindingOp::SignalReason) {
    if (!Get(isolate, context, target, "abort.state", &value) || !Signal::Read(value)) return Error(isolate, "Invalid signal");
    if (op == BindingOp::SignalAborted) return result.Set(!pyv8c_signal_active(Signal::Read(value)));
    if (!Get(isolate, context, target, "abort.reason", &value)) return;

    return result.Set(value);
  }
  if (op == BindingOp::ControllerSignal || op == BindingOp::ControllerAbort) {
    if (!Get(isolate, context, target, "abort.signal", &value) || !value->IsObject())
      return Error(isolate, "Invalid controller");
    if (op == BindingOp::ControllerSignal) return result.Set(value);
    auto signal = value.As<v8::Object>();
    if (!Get(isolate, context, signal, "abort.state", &value)) return;
    auto* state = Signal::Read(value);
    if (!state) return Error(isolate, "Invalid signal");
    const auto signal_id = pyv8c_signal_active(state);
    if (!pyv8c_signal_abort(state)) return;
    auto reason = info[0]->IsUndefined() ? AbortError(isolate) : info[0];
    if (!Set(isolate, context, signal, "abort.reason", reason)) return;
    while (auto key = FetchCall(session_.runtime_, FetchOp::Match, 0, 0, signal_id)) {
      if (!pending_.contains(key)) throw std::runtime_error("Missing fetch resolver");
      Finish(key, reason);
    }
    ListenerInput input{ListenerOp::Signal, 0, session_.RealmId()};
    input.name = HostBytes::From("abort");
    if (session_.events_.ResolveTarget(input, signal)) session_.events_.RunEvent(context, input, signal, {});
    return;
  }
  if (op != BindingOp::Fetch) {
    if (!Get(isolate, context, target, "response.state", &value)) return;
    auto* state = Response::Read(value);
    if (!state) return Error(isolate, "Invalid Response");
    if (op == BindingOp::BodyUsed) return result.Set(pyv8c_response_used(state));
    if (op == BindingOp::ResponseStatus) return result.Set(pyv8c_response_status(state));
    if (op == BindingOp::ResponseUrl) {
      auto url = pyv8c_response_url(state);
      return result.Set(V8String(isolate, {url.data, url.len}));
    }
    HostBytes bytes{};
    if (!pyv8c_response_take(state, &bytes)) return Error(isolate, "Body already read");
    std::unique_ptr<ResponseState, decltype(&pyv8c_response_release_body)> body_lease(
        state, pyv8c_response_release_body);
    auto text = V8String(isolate, {bytes.data, bytes.len});
    if (op == BindingOp::ResponseText) return result.Set(text);
    if (v8::JSON::Parse(context, text).ToLocal(&value)) result.Set(value);
    return;
  }

  v8::Local<v8::Promise::Resolver> resolver;
  if (!v8::Promise::Resolver::New(context).ToLocal(&resolver)) return;
  result.Set(resolver->GetPromise());
  auto reject = [&](const char* message) {
    resolver->Reject(context, v8::Exception::TypeError(String(isolate, message))).FromMaybe(false);
  };
  if (!info[0]->IsString()) return reject("Expected a URL string");
  const auto address = Utf8(isolate, info[0].As<v8::String>());
  v8::Local<v8::Object> signal;
  auto kind = PageResource::Fetch;
  std::string method;
  std::uint32_t options = 0;
  if (!info[1]->IsNullOrUndefined()) {
    if (!info[1]->IsObject()) return reject("Expected RequestInit");
    v8::TryCatch errors(isolate);
    auto init = info[1].As<v8::Object>();
    for (auto key : {"body", "credentials", "headers", "method", "mode", "redirect", "signal"}) {
      if (!init->Get(context, String(isolate, key)).ToLocal(&value)) {
        if (!errors.HasTerminated()) resolver->Reject(context, errors.Exception()).FromMaybe(false);
        return;
      }
      if (value->IsUndefined()) continue;
      if (std::strcmp(key, "credentials") == 0) {
        if (!Enum(isolate, context, value, idl_abi::RequestCredentials, kind)) {
          if (!errors.HasTerminated()) resolver->Reject(context, errors.Exception()).FromMaybe(false);
          return;
        }
      } else if (std::strcmp(key, "signal") == 0) {
        if (value->IsNull()) continue;
        if (!value->IsObject() || value->IsProxy()) return reject("Invalid signal");
        signal = value.As<v8::Object>();
      } else if (std::strcmp(key, "method") == 0 && value->IsString()) {
        method = Utf8(isolate, value.As<v8::String>());
        options |= 1;
      } else {
        options |= 2;
      }
    }
  }
  if (!pyv8c_fetch_supported(HostBytes::From(method), options)) return reject("Unsupported RequestInit");
  if (!WebSession::ActiveSession(context)) return reject("Inactive document");
  const auto document = context->GetEmbedderData(window_plan::ContextSlotIndex(window_plan::ContextSlot::Document));
  const auto document_id = session_.Unwrap(document);
  if (!document_id) return Error(isolate, "document is unavailable", "InvalidStateError");
  WebSession::Reply url_reply(&session_, {DomOperation::DocumentUrl, document_id});
  if (!url_reply.Check()) return;
  const auto base_value = String(isolate, url_reply.value.text, url_reply.value.text_len);
  const auto base = Utf8(isolate, base_value);

  const auto realm = session_.RealmId();
  auto state = std::make_shared<FetchHandles>();
  state->context.Reset(isolate, context);
  state->resolver.Reset(isolate, resolver);
  state->realm = realm;
  std::uint64_t signal_id = 0;
  if (!signal.IsEmpty()) {
    if (!Get(isolate, context, signal, "abort.state", &value) || !Signal::Read(value)) return reject("Invalid signal");
    signal_id = pyv8c_signal_active(Signal::Read(value));
    if (!signal_id) {
      if (Get(isolate, context, signal, "abort.reason", &value)) resolver->Reject(context, value).FromMaybe(false);
      return;
    }
  }
  const auto page = session_.host_->RealmPage(realm);
  int status = session_.resources_.Fetch(page, address, base, 0, state->key,
      [this, state](int error, const HttpResponseView& response) {
        auto ctx = state->context.Get(session_.isolate_);
        v8::Context::Scope scope(ctx);
        v8::Local<v8::Object> object;
        bool failed = error || !Instance(ctx, Receiver::Response, &object);
        if (!failed) {
          auto* data = pyv8c_response_new(response.status, HostBytes::From(response.url), HostBytes::From(response.body));
          failed = !data || !Set(session_.isolate_, ctx, object, "response.state", Response::Own(session_.isolate_, data));
        }
        if (!FetchCall(session_.runtime_, FetchOp::Complete, state->key, 0, failed)) return;
        if (!failed) state->result.Reset(session_.isolate_, object);
        v8::Local<v8::Function> callback;
        auto id = v8::BigInt::NewFromUnsigned(session_.isolate_, state->key);
        if (!v8::Function::New(ctx, Deliver, id).ToLocal(&callback) ||
            session_.host_->QueueCallback(state->realm, callback))
          Finish(state->key, AbortError(session_.isolate_));
      }, kind);
  if (status) return reject("Failed to fetch");
  pending_.emplace(state->key, state);
  FetchCall(session_.runtime_, FetchOp::Register, state->key, realm, signal_id);
}
