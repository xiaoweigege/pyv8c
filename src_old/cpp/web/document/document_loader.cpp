#include "web/web_session.h"

int WebSession::Commit(std::uint64_t& realm, std::uint64_t sequence) {
  return pyv8c_web_commit(runtime_, &adapter_, realm, 0, sequence, &realm);
}

std::int32_t WebSession::OpenWindow(void* data, const NavigationPlan* plan,
                                    std::uint64_t* realm) noexcept {
  auto& session = *static_cast<WebSession*>(data);
  auto& host = *session.host_;
  ObjectHandle page{};
  try {
    DocumentToken document{};
    if (plan->action == NavigationAction::Commit)
      return host.ReplaceWindow(plan->realm, &document, realm, plan->parent, &plan->origin);
    if (plan->action != NavigationAction::Create || host.GetRealm(plan->parent).IsEmpty())
      return static_cast<int>(RuntimeStatus::StaleDocument);
    ObjectInfo owner{};
    if (auto error = pyv8c_object_info(session.runtime_, host.RealmPage(plan->parent), &owner)) return error;
    if (auto error = host.CreatePage(owner.parent, &page)) return error;
    if (!host.CurrentDocument(page, &document)) *realm = host.CreateRealm(document, plan->origin);
    if (*realm) return 0;
  } catch (...) {}
  // No Realm was returned, so the caller cannot release this provisional handle.
  if (page.id && host.CloseObject(page)) session.release_failed_ = true;
  return static_cast<int>(RuntimeStatus::Panic);
}
