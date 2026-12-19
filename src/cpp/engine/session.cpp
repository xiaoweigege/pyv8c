#include "engine/session.h"
#include "embedder/platform_service.h"
#include "resources/http_response.h"

EngineSession::EngineSession(Runtime* rt, const idl_abi::WindowPlan& plan)
    : host(AcquireV8Platform(), window_plan::BindingPlanView(plan), rt), policy(host.binding_plan()) {}

extern "C" {
void* engine_acquire() noexcept {
  try { return new V8Platform::Lease(AcquireV8Platform()); } catch (...) { return nullptr; }
}
void engine_release(void* lease) noexcept { delete static_cast<V8Platform::Lease*>(lease); }
int engine_create(Runtime* rt, const idl_abi::WindowPlan* plan, void* diagnostics,
                  const ExtensionEntry* entries, std::size_t count, EngineSession** out) noexcept {
  try {
    auto s = std::make_unique<EngineSession>(rt, *plan);
    s->policy.diagnostics = diagnostics;
    for (std::size_t i = 0; i < count; ++i) {
      const auto& item = entries[i];
      if (!s->policy.entries.emplace(item.id, window_plan::Policy::Entry{item.callback, item.data,
          item.json ? item.json : "", item.frame_json ? item.frame_json : ""}).second) return 1;
    }
    *out = s.release();
    return 0;
  } catch (...) { return 255; }
}
int engine_mount(EngineSession* s, DocumentToken token) noexcept {
  return s->Enter([&] {
    s->web = std::make_unique<WebSession>(s->host, &s->policy);
    auto realm = s->host.CreateRealm(token);
    return realm && s->web->Install(s->host.GetRealm(realm)) ? 0 : 255;
  });
}
int engine_destroy(EngineSession* raw, ObjectHandle browser) noexcept {
  std::unique_ptr<EngineSession> s(raw);
  const int status = s->Enter([&] {
    const int result = s->host.CloseObject(browser);
    const bool ok = !s->web || s->web->Close();
    s->web.reset();
    return ok ? result : 255;
  });
  s->web.reset();
  return s->host.Close() ? status : 255;
}
int engine_execute(void* data, const EvaluationView* task) noexcept {
  return V8Runtime::ExecuteTask(&static_cast<EngineSession*>(data)->host, task);
}
int engine_apply(EngineSession* s, EngineAction action, std::uint64_t key, std::uint32_t id) noexcept {
  return s->Enter([&] {
    switch (action) {
      case EngineAction::Collect: s->host.CollectRealms(); break;
      case EngineAction::DeliverResource: s->web->Resources().Deliver(key); break;
      case EngineAction::Document: s->web->ScheduleLoad(key); break;
      case EngineAction::Timer: s->web->Timers().PostDue(key, id); break;
      case EngineAction::Cancel: s->web->Resources().Cancel(key); break;
      default: return 1;
    }
    return 0;
  });
}
int engine_commit(EngineSession* s, std::uint64_t realm, std::uint64_t sequence) noexcept {
  return s->Enter([&] { return s->web->Commit(realm, sequence); });
}
int engine_fetch(EngineSession* s, ObjectHandle page, HostBytes url, std::uint64_t deadline,
                 std::uint64_t sequence, std::uint64_t* request) noexcept {
  return s->Enter([&] {
    return s->web->Resources().Fetch(page, {url.data, url.len}, {}, deadline, *request,
      [s, sequence](int error, const HttpResponseView& response) {
        pyv8c_page_response(s->host.runtime(), sequence, error, response.status,
                             HostBytes::From(response.url), HostBytes::From(response.body));
      });
  });
}
}
