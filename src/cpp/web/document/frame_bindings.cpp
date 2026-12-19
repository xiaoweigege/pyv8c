#include "web/web_session.h"
#include "web/bindings/conversions.h"
#include "idl/policy.h"
#include "idl/window_context.h"
#include <stdexcept>

using namespace webv8;
using namespace window_plan;

void WebSession::PublishChildren(std::uint64_t parent) {
  auto context = host_->OwnedContext(parent, this);
  if (context.IsEmpty()) return;
  v8::Context::Scope scope(context);
  Navigation list(this, {NavigationOp::ChildRealms, 0, parent});
  std::vector<v8::Local<v8::Value>> children;
  for (std::size_t i = 0; i < list.count; ++i) {
    auto child = host_->GetRealm(list.children[i]);
    if (!child.IsEmpty()) children.push_back(child->Global());
  }
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Children), v8::Array::New(isolate_, children.data(), children.size()));
}

void WebSession::InstallFrame(const NavigationPlan& frame) {
  auto parent = host_->GetRealm(frame.parent);
  auto child = host_->GetRealm(frame.realm);
  auto top = host_->GetRealm(frame.top);
  if (parent.IsEmpty() || top.IsEmpty() || child.IsEmpty())
    throw std::runtime_error("iframe Realm installation failed");
  child->SetEmbedderData(ContextSlotIndex(ContextSlot::Parent), parent->Global());
  child->SetEmbedderData(ContextSlotIndex(ContextSlot::Top), top->Global());
  if (frame.same_origin) child->SetEmbedderData(ContextSlotIndex(ContextSlot::Frame), Wrap(frame.node));
  auto state = parent->GetEmbedderData(ContextSlotIndex(ContextSlot::Policy));
  if (state->IsExternal()) {
    auto pointer = state.As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault);
    static_cast<Policy*>(pointer)->Attach(child, isolate_, true);
  }
}

void WebSession::RemoveFrame(const NavigationPlan& frame) {
  if (frame.cancel) resources_.Cancel(frame.cancel);
  const ObjectHandle page = host_->RealmPage(frame.realm);
  auto child = host_->OwnedContext(frame.realm, this);
  if (!host_->DetachRealm(frame.realm)) release_failed_ = true;
  if (!child.IsEmpty()) {
    for (auto slot : {ContextSlot::Parent, ContextSlot::Top, ContextSlot::Frame})
      child->SetEmbedderData(ContextSlotIndex(slot), v8::Null(isolate_));
  }
  if (page.id && host_->CloseObject(page)) release_failed_ = true;
}

std::int32_t WebSession::Frame(void* data, const NavigationPlan* plan) noexcept {
  auto& s = *static_cast<WebSession*>(data);
  try {
    switch (plan->action) {
      case NavigationAction::RetireFrame: s.RemoveFrame(*plan); break;
      case NavigationAction::Notify: s.FinishFrame(*plan); break;
      case NavigationAction::Queue: s.QueueCommit(*plan); break;
      case NavigationAction::Fetch: s.FetchFrame(*plan); break;
      default: return static_cast<int>(RuntimeStatus::InvalidArgument);
    }
    return 0;
  } catch (...) {
    return static_cast<int>(RuntimeStatus::Panic);
  }
}

void WebSession::QueueCommit(const NavigationPlan& plan) {
  auto parent = host_->GetRealm(plan.parent);
  if (parent.IsEmpty()) return;
  v8::Context::Scope scope(parent);
  auto data = SessionData();
  data->SetInternalField(1, v8::BigInt::NewFromUnsigned(isolate_, plan.node));
  data->SetInternalField(2, v8::BigInt::NewFromUnsigned(isolate_, plan.sequence));
  v8::Local<v8::Function> callback;
  if (!v8::Function::New(parent, CommitFrame, data).ToLocal(&callback) || host_->QueueCallback(plan.parent, callback))
    throw std::runtime_error("iframe navigation failed");
}

void WebSession::CommitFrame(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto data = info.Data().As<v8::Object>();
  auto* session = static_cast<WebSession*>(data->GetAlignedPointerFromInternalField(0, kWebSessionTag));
  if (!session || session->closed_) return;
  auto node = data->GetInternalField(1).As<v8::BigInt>()->Uint64Value();
  auto sequence = data->GetInternalField(2).As<v8::BigInt>()->Uint64Value();
  std::uint64_t replacement = 0;
  if (pyv8c_web_commit(session->runtime_, &session->adapter_, 0, node, sequence, &replacement) &&
      !info.GetIsolate()->IsExecutionTerminating())
    Error(info.GetIsolate(), "iframe document replacement failed", "InvalidStateError");
}
