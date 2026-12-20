#include "web/web_session.h"
#include "web/bindings/conversions.h"

using namespace webv8;

void EventRegistry::Detach(std::uint64_t realm) {
  ReleaseRetired();
  std::erase_if(event_objects_, [realm](const auto& item) { return item.second.realm == realm; });
}

void EventRegistry::Close() {
  ReleaseRetired();
  if (!callbacks_.empty()) session_.release_failed_ = true;
  event_objects_.clear();
  callbacks_.clear();
}

void EventRegistry::ReleaseRetired() {
  if (callbacks_.empty()) return;
  std::uint64_t ids[64];
  std::size_t count;
  do {
    if (pyv8c_event_retired(session_.runtime_, ids, std::size(ids), &count)) {
      session_.release_failed_ = true;
      return;
    }
    for (std::size_t i = 0; i < count; ++i) callbacks_.erase(ids[i]);
  } while (count == std::size(ids));
}

void EventRegistry::CollectEventObject(const v8::WeakCallbackInfo<EventObject>& info) {
  auto* entry = info.GetParameter();
  auto& registry = *entry->registry;
  auto id = entry->id;
  entry->target.Reset();
  ListenerInput input{ListenerOp::ReleaseObject, 0, entry->realm, 0, id};
  std::uint64_t ignored = 0;
  if (pyv8c_event_listener(registry.session_.runtime_, &input, &ignored))
    registry.session_.release_failed_ = true;
  registry.event_objects_.erase(id);
  registry.ReleaseRetired();
}

bool EventRegistry::ResolveTarget(ListenerInput& input, v8::Local<v8::Object> target) {
  auto* isolate_ = session_.isolate_;
  for (const auto& [id, entry] : event_objects_) {
    if (entry.target.Get(isolate_) == target) {
      input.object = id;
      break;
    }
  }
  if (!input.object) {
    ListenerInput create{ListenerOp::CreateObject, 0, input.realm};
    if (pyv8c_event_listener(session_.runtime_, &create, &input.object)) return false;
    auto& entry = event_objects_[input.object];
    entry = {this, input.object, input.realm, v8::Global<v8::Object>(isolate_, target)};
    entry.target.SetWeak(&entry, CollectEventObject, v8::WeakCallbackType::kParameter);
  }
  return true;
}

void EventRegistry::Bind(const v8::FunctionCallbackInfo<v8::Value>& info, ListenerInput& input, bool read) {
  auto* isolate_ = info.GetIsolate();
  auto context = isolate_->GetCurrentContext();
  auto target = info.This();
  auto value = info[input.op == ListenerOp::Add || input.op == ListenerOp::Remove ? 1 : 0];
  if (!read && value->IsFunction()) {
    // Only V8 can compare function identity. Rust decides whether this is a
    // duplicate registration, a distinct capture listener, or a handler slot.
    for (const auto& [id, entry] : callbacks_) {
      if (entry.function.Snapshot(isolate_) == value) {
        input.identity = entry.identity;
        break;
      }
    }
    if (!input.identity) input.identity = ++next_identity_;
  }
  std::uint64_t id = 0;
  auto status = pyv8c_event_listener(session_.runtime_, &input, &id);
  if (status == static_cast<int>(RuntimeStatus::NotSupported))
    return Error(isolate_, "Event type unavailable", "NotSupportedError");
  if (status) return Error(isolate_, "Invalid event target", "InvalidStateError");
  if (read) {
    if (!id) return info.GetReturnValue().SetNull();
    return info.GetReturnValue().Set(callbacks_.at(id).function.Snapshot(isolate_));
  }
  if (input.op == ListenerOp::Remove || !input.identity) {
    if (id && input.object)
      target->DeletePrivate(context, callbacks_.at(id).anchor.Get(isolate_)).FromMaybe(false);
    if (id) callbacks_.erase(id);
    return;
  }
  auto& entry = callbacks_[id];
  entry.identity = input.identity;
  entry.function.Register(isolate_, value.As<v8::Function>(), input.object != 0);
  // Standalone JS targets must not be kept alive by their own closures.
  if (input.object) {
    if (entry.anchor.IsEmpty()) entry.anchor.Reset(isolate_, v8::Private::New(isolate_));
    target->SetPrivate(context, entry.anchor.Get(isolate_), value).Check();
  }
}

v8::Local<v8::Function> EventRegistry::Resolve(const EventCall& call, v8::Local<v8::Object> receiver) {
  auto it = callbacks_.find(call.callback);
  if (it == callbacks_.end()) return {};
  auto* isolate = session_.isolate_;
  auto fn = it->second.function.Snapshot(isolate);
  // A nested dispatch may register this function again before the outer call returns.
  if (call.once) {
    auto& anchor = it->second.anchor;
    if (!anchor.IsEmpty())
      receiver->DeletePrivate(isolate->GetCurrentContext(), anchor.Get(isolate)).FromMaybe(false);
    callbacks_.erase(it);
  }
  return fn;
}
