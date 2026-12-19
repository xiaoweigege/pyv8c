#include "web/web_session.h"
#include "test_support.h"
#include <iostream>
namespace pyv8c::tests {
bool ExerciseRejections(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan());
  TestPage page;
  auto dispose = [&](WebSession* session) { host.Run([&](auto&) { delete session; return true; }); };
  std::unique_ptr<WebSession, decltype(dispose)> session(nullptr, dispose);
  auto evaluate = [&](const char* source, const char* expected) {
    return host.Run([&](auto& owner) {
      const auto result = owner.Evaluate(page.realm, source);
      if (result.status || result.value != expected) {
        std::cerr << "Rejection notification failed: " << result.value << " " << result.error << '\n'; return false;
      }
      return true;
    });
  };
  if (!host.Run([&](auto& owner) {
    page = MakeTestPage(owner);
    session.reset(new WebSession(owner));
    return session->Install(owner.GetRealm(page.realm)); }) ||
      !evaluate("globalThis.events=[]; globalThis.onunhandledrejection=e=>events.push('unhandled:'+e.reason);"
          "globalThis.onrejectionhandled=e=>events.push('handled:'+e.reason);"
          "globalThis.promise=Promise.reject('x'); events.length", "0")) return false;
  if (!evaluate("globalThis.rejectionEvent = new PromiseRejectionEvent('test',{promise:promise,reason:'reason',cancelable:true});"
                "[rejectionEvent instanceof Event,rejectionEvent instanceof PromiseRejectionEvent,rejectionEvent.isTrusted,"
                "rejectionEvent.bubbles,rejectionEvent.cancelable,rejectionEvent.promise===promise,rejectionEvent.reason].join(',')",
                "true,true,false,false,true,true,reason")) return false;
  TaskRun run{};
  if (host.RunOneTask(0, &run) || run != TaskRun::Executed ||
      !evaluate("events.join(',')", "unhandled:x") ||
      !evaluate("promise.catch(()=>{}); events.join(',')", "unhandled:x") ||
      host.RunOneTask(0, &run) || run != TaskRun::Executed ||
      !evaluate("events.join(',')", "unhandled:x,handled:x")) return false;
  if (!evaluate("globalThis.suppressed=Promise.reject('suppressed'); suppressed.catch(()=>{}); 'ok'", "ok") ||
      host.RunOneTask(0, &run) || run != TaskRun::Idle ||
      !evaluate("events.length", "2")) return false;
  if (!evaluate("globalThis.onunhandledrejection=e=>{events.push('inside');e.promise.catch(()=>{})};"
                "Promise.reject('inside'); 'ok'", "ok") ||
      host.RunOneTask(0, &run) || run != TaskRun::Executed ||
      host.RunOneTask(0, &run) || run != TaskRun::Idle ||
      !evaluate("events.join(',')", "unhandled:x,handled:x,inside")) return false;
  if (!evaluate("globalThis.late=Promise.reject('late'); 'ok'", "ok") ||
      !evaluate("late.catch(()=>{}); 'ok'", "ok") ||
      host.RunOneTask(0, &run) ||
      !evaluate("events.length", "3")) return false;
  if (!host.Run([&](auto& owner) {
    OperationStats stats{};
    return owner.OperationsState(&stats) == 0 && !stats.pending && !stats.terminal &&
        stats.submitted == stats.consumed && owner.CloseObject(page.browser) == 0;
  })) return false;
  session.reset();
  return host.Close();
}
}
