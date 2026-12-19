#include "web/web_session.h"
#include "idl/installer.h"
#include "web/dom/property_adapter.h"
#include "idl/policy.h"
#include "idl/window_context.h"

bool WebSession::Install(v8::Local<v8::Context> context) {
  if (owner_ != std::this_thread::get_id() || closed_) return false;
  auto id = host_->FindRealm(context);
  return id && !pyv8c_web_install(runtime_, &adapter_, id);
}

std::int32_t WebSession::Mount(void* data, const NavigationPlan* plan,
                               std::uint64_t document) noexcept {
  auto& session = *static_cast<WebSession*>(data);
  try {
    if (!session.InstallBindings(plan->realm, document)) return static_cast<int>(RuntimeStatus::Panic);
    if (plan->parent) session.InstallFrame(*plan);
    else if (session.policy_)
      session.policy_->Attach(session.host_->GetRealm(plan->realm), session.isolate_);
    return 0;
  } catch (...) { return static_cast<int>(RuntimeStatus::Panic); }
}

bool WebSession::InstallBindings(std::uint64_t realm_id, std::uint64_t document_id) {
  auto context = host_->GetRealm(realm_id);
  if (context.IsEmpty()) return false;
  v8::Context::Scope scope(context);
  auto cleanup = [this, realm_id](V8Runtime::RealmExit reason) {
    if (pyv8c_web_cleanup(runtime_, &adapter_, realm_id, reason == V8Runtime::RealmExit::Detach))
      release_failed_ = true;
    return !release_failed_;
  };
  if (!host_->BindRealmCleanup(realm_id, this, cleanup)) return false;
  auto bind = [](void* session, BindingOp op) -> v8::Local<v8::Value> {
    return static_cast<WebSession*>(session)->Data(op);
  };
  window_plan::BindingInstaller installer(host_->binding_plan(), isolate_, {Handler, bind, this, PropertyAdapter::Install, policy_});
  if (!installer.InstallInterfaces(context, host_->EventTargetTemplate(realm_id), interface_templates_))
    return false;
  context->SetEmbedderData(window_plan::ContextSlotIndex(window_plan::ContextSlot::WebSession), SessionData());
  auto document = Wrap(document_id);
  if (document.IsEmpty()) return false;
  context->SetEmbedderData(window_plan::ContextSlotIndex(window_plan::ContextSlot::Document), document);
  return true;
}
