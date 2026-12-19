#include "web/web_session.h"
#include "web/bindings/conversions.h"
#include <iostream>
#include <stdexcept>
using namespace webv8;
namespace {
v8::Local<v8::Private> ObserverCallback(v8::Isolate* isolate) {
  return v8::Private::ForApi(isolate, String(isolate, "MutationObserver.callback"));
}
}  // namespace

bool ObserverRegistry::Queue(std::uint64_t realm) {
  auto context = session_.host_->GetRealm(realm);
  if (context.IsEmpty() || session_.isolate_->IsExecutionTerminating()) return false;
  v8::Context::Scope scope(context);
  v8::Local<v8::Function> callback;
  return v8::Function::New(context, Deliver, session_.SessionData()).ToLocal(&callback) &&
         session_.host_->EnqueueMicrotask(callback);
}
v8::Local<v8::Array> ObserverRegistry::Records(std::uint64_t id) {
  auto array = v8::Array::New(session_.isolate_);
  auto context = session_.isolate_->GetCurrentContext();
  std::uint32_t index = 0;
  for (;;) {
    WebSession::Reply r(&session_, {DomOperation::TakeObserverRecords, 0, id});
    if (!r.Check() || !r.value.number) break;
    auto record = v8::Object::New(session_.isolate_);
    auto p = r.value.ids;
    Put(session_.isolate_, record, "type",
        String(session_.isolate_, r.value.number == 1 ? "childList" : "attributes"));
    Put(session_.isolate_, record, "target", session_.Wrap(p[0]));
    for (auto [name, at] : {std::pair{"addedNodes", 1}, {"removedNodes", 2}}) {
      auto nodes = v8::Array::New(session_.isolate_);
      if (p[at]) nodes->Set(context, 0, session_.Wrap(p[at])).Check();
      Put(session_.isolate_, record, name, nodes);
    }
    for (auto [name, at] : {std::pair{"previousSibling", 3}, {"nextSibling", 4}}) {
      if (p[at])
        Put(session_.isolate_, record, name, session_.Wrap(p[at]));
      else
        Put(session_.isolate_, record, name, v8::Null(session_.isolate_));
    }
    if (r.value.number == 2)
      Put(session_.isolate_, record, "attributeName",
          String(session_.isolate_, r.value.text, r.value.text_len));
    else
      Put(session_.isolate_, record, "attributeName", v8::Null(session_.isolate_));
    Put(session_.isolate_, record, "attributeNamespace", v8::Null(session_.isolate_));
    Put(session_.isolate_, record, "oldValue", v8::Null(session_.isolate_));
    array->Set(context, index++, record).Check();
  }
  return array;
}
void ObserverRegistry::Deliver(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto* s = static_cast<WebSession*>(
      info.Data().As<v8::Object>()->GetAlignedPointerFromInternalField(0, kWebSessionTag));
  if (!s || s->closed_) return;
  const auto agent = s->host_->AgentForContext(info.GetIsolate()->GetCurrentContext());
  auto& registry = s->observers_;
  WebSession::Reply batch(s, {DomOperation::DeliverObservers, 0, 0, agent});
  if (!batch.Check()) return;
  // JS may disconnect a later observer or remove its entire frame.
  for (std::size_t i = 0; i < batch.value.ids_len; ++i) {
    auto id = batch.value.ids[i];
    auto found = registry.observers_.find(id);
    if (found == registry.observers_.end()) continue;
    auto context = s->host_->GetRealm(found->second.callback_realm);
    if (context.IsEmpty()) continue;
    auto object = found->second.object.Get(s->isolate_);
    auto callback = found->second.callback.Get(s->isolate_);
    v8::Context::Scope scope(context);
    v8::TryCatch errors(s->isolate_);
    auto records = registry.Records(id);
    if (!records->Length()) continue;
    v8::Local<v8::Value> args[]{records, object};
    v8::Local<v8::Value> ignored;
    if (!s->host_->Call(context, callback, object, 2, args).ToLocal(&ignored)) {
      if (errors.HasTerminated()) return;
      std::cerr << "MutationObserver callback threw\n";
    }
  }
}

void ObserverRegistry::Invoke(BindingOp op, const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto context = session_.isolate_->GetCurrentContext();
  auto object = info.This();
  if (op == BindingOp::ObserverConstructor) {
    if (!info.IsConstructCall() || !info[0]->IsFunction())
      return Error(session_.isolate_, "callback required");
    auto id = session_.host_->AllocateObserverId();
    if (!id) return Error(session_.isolate_, "observer identity exhausted");
    if (!object->SetPrivate(context, ObserverCallback(session_.isolate_), info[0]).FromMaybe(false)) return;
    object->SetInternalField(0, v8::BigInt::NewFromUnsigned(session_.isolate_, id));
    return info.GetReturnValue().Set(object);
  }
  v8::Local<v8::Value> fn;
  if (object->InternalFieldCount() != 1 ||
      !object->GetPrivate(context, ObserverCallback(session_.isolate_)).ToLocal(&fn) || !fn->IsFunction())
    return Error(session_.isolate_, "Invalid observer receiver");
  const auto id = object->GetInternalField(0).As<v8::BigInt>()->Uint64Value();
  if (op == BindingOp::Disconnect) {
    WebSession::Reply reply(&session_, {DomOperation::DisconnectObserver, 0, id});
    if (reply.Check()) observers_.erase(id);
    return;
  }
  if (op == BindingOp::TakeRecords) return info.GetReturnValue().Set(Records(id));

  if (op != BindingOp::Observe) throw std::logic_error("invalid observer adapter");
  if (!info[1]->IsObject()) return Error(session_.isolate_, "observe requires a target and options");
  auto target = session_.Unwrap(info[0]);
  if (!target) return Error(session_.isolate_, "Invalid Node");
  auto opts = info[1].As<v8::Object>();
  std::uint64_t flags = 0;
  std::vector<std::vector<std::uint16_t>> names;
  std::vector<DomText> filter;
  v8::Local<v8::Value> sequence;
  if (!opts->Get(context, String(session_.isolate_, "attributeFilter")).ToLocal(&sequence)) return;
  if (!sequence->IsUndefined()) {
    if (!StringSequence(session_.isolate_, context, sequence, names)) return;
    flags |= 32;
    for (const auto& name : names) filter.push_back(View(name));
  }
  for (auto [name, bit] : idl_abi::ObserverOptions) {
    v8::Local<v8::Value> value;
    if (!opts->Get(context, String(session_.isolate_, name)).ToLocal(&value)) return;
    if (bit == 2 && !value->IsUndefined()) flags |= 16;
    if (value->BooleanValue(session_.isolate_)) flags |= bit;
  }
  // Option getters may have retired the constructor or callback Realm.
  v8::Local<v8::Context> creation;
  auto realm = object->GetCreationContext().ToLocal(&creation)
                   ? session_.host_->FindRealm(creation) : 0;
  auto callback_realm = fn.As<v8::Function>()->GetCreationContext().ToLocal(&creation)
                            ? session_.host_->FindRealm(creation)
                            : 0;
  if (!realm || !callback_realm) return;
  auto [it, inserted] = observers_.try_emplace(id);
  const int status = pyv8c_dom_observe(session_.runtime_, id, target, flags, realm, callback_realm,
                                        filter.data(), filter.size());
  if (status) {
    if (inserted) observers_.erase(it);
    return Error(session_.isolate_, "native DOM operation failed",
                 status == static_cast<int>(RuntimeStatus::NotSupported) ? "NotSupportedError" : "TypeError");
  }
  if (inserted) {
    it->second.callback_realm = callback_realm;
    it->second.object.Reset(session_.isolate_, object);
    it->second.callback.Reset(session_.isolate_, fn.As<v8::Function>());
  }
}
