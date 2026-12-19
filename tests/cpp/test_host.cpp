#include "support/web_session.h"
#include "probe_abi.h"
#include "test_support.h"

#include <iostream>
#include <semaphore>
#include <stdexcept>
#include <thread>

#include "support/counter_session.h"

namespace pyv8c::tests {
namespace {
struct ExpectedFailure {};

bool ExerciseHost(V8Runtime& host) {
  // An owner thread is insufficient: no V8 handles may be used outside Run.
  if (host.CreateRealm({}) != 0 || !host.GetRealm(1).IsEmpty() || host.AttachSession()) return false;
  TestPage failed;
  try {
    host.Run([&](auto& entered) -> bool {
      failed = MakeTestPage(entered);
      auto context = entered.GetRealm(failed.realm);
      if (context.IsEmpty()) return false;
      WebSession dom(entered);
      CounterSession native(entered);
      if (!dom.Install(context) || !native.Install(context) ||
          !WebSessionTestAccess::Evaluate(dom, context,
              "globalThis.keep = createCounter(12); document.body.id = 'failure'; 'ok'", "ok"))
        return false;
      // Session destructors must release wrappers/pins while Run is unwinding.
      throw ExpectedFailure{};
    });
    std::cerr << "Host exception-unwind fixture did not throw\n";
    return false;
  } catch (const ExpectedFailure&) {
  }
  if (!host.Run([&](auto& entered) {
    auto* runtime = entered.AttachSession();
    if (!runtime) return false;
    CounterStats stats{};
    DomRequest request{DomOperation::ReadDomStats};
    DomReply reply{};
    const bool released = pyv8c_runtime_stats(runtime, &stats) == 0 && stats.live == 0 &&
        pyv8c_dom_call(runtime, &request, &reply, nullptr) == 0 && reply.ids_len == 3 && reply.ids[2] == 0;
    pyv8c_dom_reply_free(&reply);
    entered.DetachSession();
    return released && entered.ReleaseRealm(failed.realm) &&
           !entered.ReleaseRealm(failed.realm) && entered.GetRealm(failed.realm).IsEmpty() &&
           entered.CloseObject(failed.browser) == 0;
  })) return false;

  // A Session may live across owner entries. Its lease must block Close even
  // when no Run is active, and permit teardown from a subsequent owner entry.
  std::unique_ptr<CounterSession> lease;
  const bool attached = host.Run([&](auto& entered) {
    lease = std::make_unique<CounterSession>(entered);
    return true;
  });
  if (!attached) return false;
  const bool blocked = !host.Close();
  if (!host.Run([&](auto&) { lease.reset(); return true; }) || !blocked) return false;

  return host.Run([&](auto& entered) {
    auto* isolate = entered.isolate();
    const auto first = MakeTestPage(entered), second = MakeTestPage(entered);
    auto realm_a = entered.GetRealm(first.realm), realm_b = entered.GetRealm(second.realm);
    if (realm_a.IsEmpty() || realm_b.IsEmpty() || first.realm == second.realm || first.realm == failed.realm ||
        entered.FindRealm(realm_a) != first.realm || entered.FindRealm(realm_b) != second.realm ||
        entered.Close() || !entered.GetRealm(failed.realm).IsEmpty()) return false;
    const bool dom_ok = ExerciseDom(entered, isolate, realm_a);
    const bool pin_ok = ExerciseWrapperFailure(entered);
    if (!dom_ok || !pin_ok || !ExerciseRealm(isolate, realm_a, "realm-a") ||
        !ExerciseRealm(isolate, realm_b, "realm-b") ||
        !ExerciseOwnership(entered, isolate, realm_a, realm_b) ||
        !ExerciseSharedHost(entered, isolate)) return false;
    LifecycleStats stats{};
    return entered.Run([](auto& nested) { return nested.IsEntered() && !nested.Close(); }) &&
        entered.CloseObject(first.browser) == 0 && entered.CloseObject(second.browser) == 0 &&
        entered.LifecycleState(&stats) == 0 && stats.live == 0 && entered.RealmCount() == 0 &&
        ExerciseLifecycle(entered) && ExerciseOperations(entered);
  });
}
}

bool ExerciseHosts(V8Platform& environment) {
  // A second environment must fail before touching process-global V8 state.
  try {
    V8Platform duplicate(nullptr);
    return false;
  } catch (const std::logic_error&) {
  }
  for (int cycle = 0; cycle < 5; ++cycle) {
    V8Runtime host(environment.Acquire(), TestBindingPlan());
    if (environment.Close() || !ExerciseHost(host)) {
      std::cerr << "Host lifecycle failed in cycle " << cycle << '\n';
      return false;
    }
    // Separate Hosts have distinct Isolates. No V8 handles cross this boundary.
    V8Runtime other(environment.Acquire(), TestBindingPlan());
    DocumentToken foreign_document{};
    if (!host.Run([&](auto& entered) {
      const auto page = MakeTestPage(entered);
      foreign_document = page.document;
      return entered.CloseObject(page.browser) == 0;
    })) return false;
    bool rejected = false;
    bool worker_succeeded = false;
    std::exception_ptr worker_error;
    std::thread wrong_owner([&] {
      rejected = !host.Close() && !host.Run([](auto&) { return true; }) &&
          host.CreateRealm({}) == 0 && host.GetRealm(1).IsEmpty() && !environment.Close();
      try {
        V8Runtime worker(environment.Acquire(), TestBindingPlan());
        worker_succeeded = worker.Run([](auto& entered) {
          const auto page = MakeTestPage(entered);
          return ExerciseRealm(entered.isolate(), entered.GetRealm(page.realm), "worker-owner") &&
              entered.CloseObject(page.browser) == 0;
        }) && worker.Close();
      } catch (...) {
        worker_error = std::current_exception();
      }
    });
    wrong_owner.join();
    if (worker_error) std::rethrow_exception(worker_error);
    if (!rejected || !worker_succeeded || !host.Close() || !host.Close() || host.RealmCount() != 0 ||
        host.isolate() != nullptr || host.AttachSession() != nullptr ||
        host.CreateRealm({}) != 0 || host.Run([](auto&) { return true; })) return false;
    if (!other.Run([&](auto& entered) {
      const auto page = MakeTestPage(entered);
      ObjectHandle unchanged = page.profile;
      if (entered.CreateRealm(foreign_document) != 0 ||
          entered.CreateProfile(foreign_document.page, &unchanged) !=
              static_cast<int>(RuntimeStatus::UnknownObject) || unchanged.id != page.profile.id)
        return false;
      return ExerciseRealm(entered.isolate(), entered.GetRealm(page.realm), "independent") &&
          entered.CloseObject(page.browser) == 0;
    }) || !other.Close()) return false;
  }
  // Platform shutdown must also wait for a Host owned solely by another
  // thread, after all main-thread Hosts have already been destroyed.
  std::binary_semaphore ready(0), finish(0);
  bool worker_closed = false;
  std::exception_ptr worker_error;
  std::thread owner([&] {
    try {
      V8Runtime worker(environment.Acquire(), TestBindingPlan());
      ready.release();
      finish.acquire();
      worker_closed = worker.Close();
    } catch (...) {
      worker_error = std::current_exception();
      ready.release();
    }
  });
  ready.acquire();
  const bool platform_blocked = !environment.Close();
  finish.release();
  owner.join();
  if (worker_error) std::rethrow_exception(worker_error);
  return platform_blocked && worker_closed;
}
}
