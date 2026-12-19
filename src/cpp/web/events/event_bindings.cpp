#include "web_state_abi.h"
#include "web/bindings/instance_state.h"
#include "idl/receiver.h"
#include "web/web_session.h"
#include "web/bindings/adapters.h"
#include "web/bindings/conversions.h"
#include "idl/window_context.h"
#include <stdexcept>

using namespace webv8;
using EventStorage = InstanceState<EventState, pyv8c_event_drop>;
namespace {
// Private slots preserve Event identity even if script freezes the wrapper
// or shadows an IDL accessor. No persistent handles outlive the Event.
v8::Local<v8::Private> Slot(v8::Isolate* isolate, const char* name) {
  return v8::Private::ForApi(isolate, String(isolate, name));
}
struct EventView {
  v8::Local<v8::Context> context;
  v8::Local<v8::Object> object;
  v8::Isolate* isolate = v8::Isolate::GetCurrent();
  v8::Local<v8::Value> Get(const char* key) const {
    return object->GetPrivate(context, Slot(isolate, key)).ToLocalChecked();
  }
  void Set(const char* key, v8::Local<v8::Value> value) const {
    object->SetPrivate(context, Slot(isolate, key), value).Check();
  }
  EventState* state = nullptr;
  void Init(bool bubbles, bool cancelable, bool composed, bool trusted) {
    state = pyv8c_event_new(bubbles, cancelable, composed, trusted);
    Set("event.state", EventStorage::Own(isolate, state));
  }
  std::uint32_t Apply(EventField field) {
    if (!state) state = EventStorage::Read(Get("event.state"));
    return pyv8c_event_state(state, field);
  }
};
}

void WebSession::ConstructEvent(const v8::FunctionCallbackInfo<v8::Value>& info, bool rejection) {
  auto isolate = info.GetIsolate();
  auto context = isolate->GetCurrentContext();
  if (!info.IsConstructCall() || !info.Length()) return Error(isolate, "Event requires a type and new");
  v8::Local<v8::String> type;
  if (!info[0]->ToString(context).ToLocal(&type)) return;
  EventView event{context, info.This()};
  bool flags[3]{};
  int index = 0;
  if (!info[1]->IsNullOrUndefined()) {
    if (!info[1]->IsObject()) return Error(isolate, "Expected EventInit dictionary");
    for (auto key : idl_abi::EventOptions) {
      v8::Local<v8::Value> value;
      if (!info[1].As<v8::Object>()->Get(context, String(isolate, key)).ToLocal(&value)) return;
      flags[index++] = value->BooleanValue(isolate);
    }
  }
  if (rejection) {
    if (!info[1]->IsObject()) return Error(isolate, "PromiseRejectionEvent requires a dictionary");
    auto init = info[1].As<v8::Object>();
    v8::Local<v8::Value> promise, reason;
    if (!init->Get(context, String(isolate, "promise")).ToLocal(&promise)) return;
    if (promise->IsUndefined()) return Error(isolate, "Missing required promise");
    if (!promise->IsPromise()) {
      v8::Local<v8::Promise::Resolver> resolver;
      if (!v8::Promise::Resolver::New(context).ToLocal(&resolver) ||
          !resolver->Resolve(context, promise).FromMaybe(false)) return;
      promise = resolver->GetPromise();
    }
    if (!init->Get(context, String(isolate, "reason")).ToLocal(&reason)) return;
    event.Set("event.promise", promise);
    event.Set("event.reason", reason);
  }
  event.Set("event.type", type);
  event.Set("event.target", v8::Null(isolate));
  event.Init(flags[0], flags[1], flags[2], false);
}

void EventBinding(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  const auto& member = window_plan::CallbackMember(info);
  auto context = window_plan::ResolveReceiver(info, member.receiver);
  if (context.IsEmpty()) return;
  v8::Context::Scope scope(context);
  auto op = window_plan::CallbackOperation(info, member);
  EventView event{context, info.This()};
  auto result = info.GetReturnValue();
  switch (op) {
    case BindingOp::QueueMicrotask: {
      if (!info[0]->IsFunction()) return Error(isolate, "queueMicrotask requires a callback");
      static_cast<V8Runtime*>(isolate->GetData(0))->EnqueueMicrotask(info[0].As<v8::Function>());
      return;
    }
    case BindingOp::RejectionPromise: return result.Set(event.Get("event.promise"));
    case BindingOp::RejectionReason: return result.Set(event.Get("event.reason"));
    case BindingOp::EventTrusted: return result.Set(bool(event.Apply(EventField::Trusted)));
    case BindingOp::EventType: return result.Set(event.Get("event.type"));
    case BindingOp::EventTargetValue: return result.Set(event.Get("event.target"));
    case BindingOp::EventCurrent: if (!event.Apply(EventField::Phase)) return result.SetNull();
      return result.Set(event.Get("event.current"));
    case BindingOp::EventPhase: return result.Set(event.Apply(EventField::Phase));
    case BindingOp::EventBubbles: return result.Set(bool(event.Apply(EventField::Bubbles)));
    case BindingOp::EventCancelable: return result.Set(bool(event.Apply(EventField::Cancelable)));
    case BindingOp::EventComposed: return result.Set(bool(event.Apply(EventField::Composed)));
    case BindingOp::EventDefault: return result.Set(bool(event.Apply(EventField::Canceled)));
    case BindingOp::PreventDefault:
      event.Apply(EventField::Prevent);
      return;
    default: break;
  }
  auto* session = WebSession::ActiveSession(context);
  if (!session)
    return Error(isolate, "Event target is closed", "InvalidStateError");
  try {
    session->events_.BindListener(info, op);
  }
  catch (const std::exception& e) { Error(isolate, e.what(), "InvalidStateError"); }
}

void EventRegistry::BindListener(const v8::FunctionCallbackInfo<v8::Value>& info, BindingOp op) {
  auto context = session_.isolate_->GetCurrentContext();
  auto target = info.This();
  const bool listener = op == BindingOp::AddListener || op == BindingOp::RemoveListener;
  const bool read = op == BindingOp::LoadHandler || op == BindingOp::StateHandler || op == BindingOp::ErrorHandler ||
                    op == BindingOp::UnhandledHandler || op == BindingOp::HandledHandler;
  ListenerInput input{listener ? (op == BindingOp::AddListener ? ListenerOp::Add : ListenerOp::Remove)
                               : (read ? ListenerOp::GetHandler : ListenerOp::SetHandler)};
  input.realm = session_.RealmId();
  std::string type;
  switch (op) {
    case BindingOp::UnhandledHandler:
    case BindingOp::SetUnhandledHandler: type = "unhandledrejection"; break;
    case BindingOp::HandledHandler:
    case BindingOp::SetHandledHandler: type = "rejectionhandled"; break;
    case BindingOp::LoadHandler:
    case BindingOp::SetLoadHandler: type = "load"; break;
    case BindingOp::StateHandler:
    case BindingOp::SetStateHandler: type = "readystatechange"; break;
    case BindingOp::ErrorHandler:
    case BindingOp::SetErrorHandler: type = "error"; break;
    case BindingOp::DispatchEvent:
    case BindingOp::AddListener:
    case BindingOp::RemoveListener: break;
    default: return Error(session_.isolate_, "Unknown event binding");
  }
  auto value = info[listener ? 1 : 0];
  if (listener) {
    if (info.Length() < 2) return Error(session_.isolate_, "Missing event arguments");
    v8::Local<v8::String> name;
    if (!info[0]->ToString(context).ToLocal(&name)) return;
    v8::String::Utf8Value bytes(session_.isolate_, name);
    type.assign(*bytes, bytes.length());
    if (value->IsNullOrUndefined()) return;
    if (!value->IsFunction()) return Error(session_.isolate_, "Expected a function");
    if (info[2]->IsObject()) {
      v8::Local<v8::Value> option;
      auto options = info[2].As<v8::Object>();
      if (!options->Get(context, String(session_.isolate_, "capture")).ToLocal(&option)) return;
      if (option->BooleanValue(session_.isolate_)) input.flags |= 1;
      if (op == BindingOp::AddListener) {
        if (!options->Get(context, String(session_.isolate_, "once")).ToLocal(&option)) return;
        if (option->BooleanValue(session_.isolate_)) input.flags |= 2;
      }
    } else if (info[2]->BooleanValue(session_.isolate_)) input.flags |= 1;
  }
  input.name = HostBytes::From(type);
  input.node = session_.Unwrap(target);
  if (!input.node && target != context->Global()) {
    if (!ResolveTarget(input, target)) return Error(session_.isolate_, "Invalid event target");
  }
  if (op == BindingOp::DispatchEvent) {
    if (!value->IsObject() || value->IsProxy()) return Error(session_.isolate_, "Expected an Event");
    EventView event{context, value.As<v8::Object>()};
    auto name = event.Get("event.type");
    if (!name->IsString()) return Error(session_.isolate_, "Expected an Event");
    v8::String::Utf8Value bytes(session_.isolate_, name);
    input.name = {*bytes, static_cast<std::size_t>(bytes.length())};
    input.op = ListenerOp::Dispatch;
    RunEvent(context, input, target, event.object);
    if (!session_.isolate_->IsExecutionTerminating()) info.GetReturnValue().Set(!bool(event.Apply(EventField::Canceled)));
    return;
  }
  Bind(info, input, read);
}

void EventRegistry::DispatchEvent(v8::Local<v8::Context> context, std::uint64_t node, const char* type) {
  v8::Context::Scope scope(context);
  ListenerInput input{ListenerOp::TrustedDispatch, 0, session_.RealmId(), node};
  input.name = HostBytes::From(type);
  RunEvent(context, input, {}, {});
}

void EventRegistry::RunEvent(v8::Local<v8::Context> context, const ListenerInput& input,
                          v8::Local<v8::Object> receiver, v8::Local<v8::Object> supplied) {
  struct Dispatch {
    WebSession* session;
    v8::Local<v8::Object> receiver;
    bool object_target;
    EventView event;
  } dispatch{&session_, receiver, input.object != 0, {context, supplied}};
  auto invoke = [](void* data, const EventCall* call, bool* returned_false) noexcept -> HostOutcome {
    try {
      auto& [session, receiver, object_target, event] = *static_cast<Dispatch*>(data);
      auto isolate = session->isolate_;
      if (isolate->IsExecutionTerminating()) return HostOutcome::Terminated;
      auto context = event.context;
      auto fn = session->events_.Resolve(*call, receiver);
      if (fn.IsEmpty()) return HostOutcome::HostFailure;
      if (!receiver.IsEmpty()) event.Set("event.target", receiver);
      else {
        event.Set("event.target", session->Wrap(call->target));
      }
      auto current = call->current ? session->Wrap(call->current) : (object_target ? receiver : context->Global());
      event.Set("event.current", current);
      v8::TryCatch errors(isolate);
      errors.SetVerbose(true);
      v8::Local<v8::Value> args[] = {event.object}, ignored;
      if (!session->host_->Call(context, fn, current, 1, args).ToLocal(&ignored))
        return errors.HasTerminated() ? HostOutcome::Terminated : HostOutcome::Exception;
      *returned_false = ignored->IsFalse();
      return HostOutcome::Completed;
    } catch (...) { return HostOutcome::HostFailure; }
  };
  auto& event = dispatch.event;
  if (supplied.IsEmpty()) {
    constexpr int slot = window_plan::ReceiverSlot(window_plan::Receiver::Event);
    auto shape = context->GetEmbedderDataV2(slot).As<v8::FunctionTemplate>()->InstanceTemplate();
    if (!shape->NewInstance(context).ToLocal(&event.object)) return;
    event.Init(false, false, false, true);
    event.Set("event.type", String(session_.isolate_, input.name.data));
  } else {
    event.state = EventStorage::Read(event.Get("event.state"));
  }
  auto status = pyv8c_event_dispatch(session_.runtime_, &input, event.state, invoke, &dispatch);
  if (status == static_cast<int>(RuntimeStatus::AlreadySettled))
    throw std::runtime_error("Event already dispatching");
  if (session_.isolate_->IsExecutionTerminating()) return;
  if (!receiver.IsEmpty()) event.Set("event.target", receiver);
  if (dispatch.event.state) dispatch.event.Set("event.current", v8::Null(session_.isolate_));
  if (status) throw std::runtime_error("event dispatch failed");
}

bool DispatchRejection(v8::Local<v8::Context> context, v8::Local<v8::Promise> promise,
                       bool handled) {
  auto* session = WebSession::ActiveSession(context);
  if (!session) return false;
  auto isolate = session->isolate_;
  constexpr int slot = window_plan::ReceiverSlot(window_plan::Receiver::Rejection);
  auto shape = context->GetEmbedderDataV2(slot).As<v8::FunctionTemplate>()->InstanceTemplate();
  EventView event{context, {}};
  if (!shape->NewInstance(context).ToLocal(&event.object)) return false;
  const char* type = handled ? "rejectionhandled" : "unhandledrejection";
  event.Set("event.type", String(isolate, type));
  event.Set("event.target", context->Global());
  event.Init(false, !handled, false, true);
  event.Set("event.promise", promise);
  event.Set("event.reason", promise->Result());
  ListenerInput input{ListenerOp::TrustedDispatch, 0, session->RealmId()};
  input.name = HostBytes::From(type);
  session->events_.RunEvent(context, input, context->Global(), event.object);
  return !isolate->IsExecutionTerminating() && bool(event.Apply(EventField::Canceled));
}
