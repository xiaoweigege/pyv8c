#include "support/web_session.h"
#include "test_support.h"
#include <iostream>

namespace pyv8c::tests {
bool ExerciseLifecycle(V8Runtime& host) {
  const auto first = MakeTestPage(host);
  ObjectHandle sibling_profile{}, sibling_page{};
  DocumentToken sibling{};
  if (host.CreateProfile(first.browser, &sibling_profile) != 0 ||
      host.CreatePage(sibling_profile, &sibling_page) != 0 ||
      host.CurrentDocument(sibling_page, &sibling) != 0) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
  const auto sibling_realm = host.CreateRealm(sibling);
  auto sibling_context = host.GetRealm(sibling_realm);
  auto first_context = host.GetRealm(first.realm);
  if (sibling_context.IsEmpty() || first_context.IsEmpty()) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }

  auto* runtime = host.AttachSession();
  if (!runtime) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
  ObjectInfo info{};
  const bool identity = pyv8c_object_info(runtime, first.document.document, &info) == 0 &&
      info.kind == static_cast<std::uint32_t>(ObjectKind::Document) &&
      info.parent.id == first.page.id && info.realm == first.realm;
  host.DetachSession();
  if (!identity) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
  ObjectHandle unchanged = first.browser;
  if (host.CreatePage(first.browser, &unchanged) != static_cast<int>(RuntimeStatus::InvalidArgument) ||
      unchanged.id != first.browser.id || host.CreateRealm(first.document) != 0) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }

  WebSession session(host);
  if (!session.Install(first_context) || !session.Install(sibling_context) ||
      !WebSessionTestAccess::Evaluate(session, first_context,
          "globalThis.retained = document.body; retained.id = 'old'; 'ok'", "ok") ||
      !WebSessionTestAccess::Evaluate(session, sibling_context, "document.body.id = 'sibling'; 'ok'", "ok")) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }

  auto current = first.document;
  auto realm = first.realm;
  for (int navigation = 0; navigation < 5; ++navigation) {
    const auto old = current;
    auto old_context = host.GetRealm(realm);
    if (host.ReplaceDocument(old, &current) != 0 || current.generation != old.generation + 1 ||
        current.document.id == old.document.id || !host.GetRealm(realm).IsEmpty() ||
        host.FindRealm(old_context) != 0 || host.CreateRealm(old) != 0 ||
        WebSessionTestAccess::Evaluate(session, old_context, "'stale success'", "stale success")) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
    DocumentToken result = current;
    if (host.ReplaceDocument(old, &result) != static_cast<int>(RuntimeStatus::StaleDocument) ||
        result.document.id != current.document.id || result.generation != current.generation) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
    realm = host.CreateRealm(current);
    auto context = host.GetRealm(realm);
    if (!realm || context.IsEmpty() || !session.Install(context) ||
        !WebSessionTestAccess::Evaluate(session, context,
            "if (typeof retained !== 'undefined') throw Error('old Realm leaked');"
            "document.body.id = 'current'; 'ok'", "ok") ||
        !WebSessionTestAccess::Evaluate(session, sibling_context, "document.body.getAttribute('id')", "sibling")) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
    LifecycleStats stats{};
    if (host.LifecycleState(&stats) != 0 || stats.pages != 2 || stats.documents != 2 ||
        stats.realms != 2 || host.RealmCount() != 2) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
  }
  auto latest_context = host.GetRealm(realm);
  if (host.CloseObject(first.profile) != 0 || host.CloseObject(first.profile) != 0 ||
      !host.GetRealm(realm).IsEmpty() || WebSessionTestAccess::Evaluate(session, latest_context, "'closed'", "closed") ||
      host.CurrentDocument(first.page, &current) != static_cast<int>(RuntimeStatus::Closed) ||
      !WebSessionTestAccess::Evaluate(session, sibling_context, "document.body.getAttribute('id')", "sibling")) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
  if (host.CloseObject(first.browser) != 0 || !session.Close()) { std::cerr << "Lifecycle check failed at " << __LINE__ << "\n"; return false; }
  const auto nodes = session.Stats();
  LifecycleStats stats{};
  return nodes.size() == 3 && nodes[2] == 0 && host.RealmCount() == 0 &&
      host.LifecycleState(&stats) == 0 && stats.live == 0 && stats.realms == 0 &&
      stats.created == stats.closed;
}
}
