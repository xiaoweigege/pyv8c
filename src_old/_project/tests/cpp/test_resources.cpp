#include "test_support.h"
#include "support/fake_resource_provider.h"
#include <barrier>
#include <iostream>
#include <thread>

namespace pyv8c::tests {
namespace {
struct Load {
  ResourceLoadReply value{};
  ~Load() { pyv8c_port_destroy(value.dispatch.port); pyv8c_waiter_destroy(value.dispatch.waiter); }
};
struct Reply { OperationReply value{}; ~Reply() { pyv8c_operation_reply_free(&value); } };
ResourceBytes Text(const char* value) {
  return {reinterpret_cast<const std::uint8_t*>(value), std::char_traits<char>::length(value)};
}
bool Start(V8Runtime& host, TestPage page, Load& load) {
  const std::uint8_t body[] = {1,0,255};
  const ResourceHeader header{Text("X-Test"), Text("snapshot")};
  const ResourceRequestView request{Text("fixture:body"), Text("POST"), &header, 1, {body, sizeof(body)}};
  const OperationOptions options{page.page, page.document, 0, nullptr, 0,
      static_cast<std::uint32_t>(OperationKind::Resource), kOperationDocumentBound};
  return pyv8c_resource_start(host.runtime(), &options, &request, &load.value) == 0;
}
bool CheckEmpty(V8Runtime& host) {
  return host.Run([](auto& entered) {
    ResourceStats resources{}; OperationStats operations{}; SchedulerStats scheduler{};
    return entered.ResourceState(&resources) == 0 && entered.OperationsState(&operations) == 0 &&
        entered.SchedulerState(&scheduler) == 0 && resources.active == 0 && operations.pending == 0 &&
        operations.terminal == 0 && scheduler.queued == 0 && scheduler.waiters == 0;
  });
}
bool Delivery(V8Platform& environment) {
  FakeResourceProvider provider;
  V8Runtime host(environment.Acquire(), TestBindingPlan()); TestPage page; Load first, second;
  if (!host.Run([&](auto& entered) {
    page = MakeTestPage(entered);
    const auto callbacks = provider.Callbacks();
    return pyv8c_resource_provider_install(entered.runtime(), &callbacks) == 0 && Start(entered, page, first) && Start(entered, page, second);
  })) return false;
  const auto& request = provider.Snapshot(1);
  if (request.url != "fixture:body" || request.method != "POST" || request.body != std::vector<std::uint8_t>{1,0,255} ||
      request.headers != std::vector<std::pair<std::string,std::string>>{{"X-Test","snapshot"}}) return false;
  auto port = provider.ClonePort(2); bool posted = false;
  std::jthread worker([&] {
    const std::uint8_t bytes[] = {'b','a','d'};
    posted = pyv8c_port_finish(port.get(), 61, bytes, sizeof(bytes)) == 0 &&
        pyv8c_port_finish(port.get(), 0, nullptr, 0) == 0;
  }); worker.join();
  TaskRun task{};
  if (!posted || host.RunOneTask(0, &task) != 0 || task != TaskRun::Executed) return false;
  Reply failed, pending;
  if (pyv8c_waiter_take(second.value.dispatch.waiter, 0, &failed.value) != 0 || failed.value.info.error != 61 ||
      failed.value.data_len != 3 || pyv8c_waiter_take(first.value.dispatch.waiter, 0, &pending.value) != 12) return false;
  // Navigation cancels the remaining external request and retires its port.
  auto late = provider.ClonePort(1);
  if (!host.Run([&](auto& entered) {
    DocumentToken next{}; return entered.ReplaceDocument(page.document, &next) == 0;
  })) return false;
  Reply cancelled;
  if (pyv8c_waiter_take(first.value.dispatch.waiter, 0, &cancelled.value) != 0 ||
      cancelled.value.info.reason != static_cast<std::uint32_t>(CancelReason::DocumentReplaced) ||
      pyv8c_port_cancel(late.get()) != 13 || provider.Pending() != 0 || !CheckEmpty(host)) return false;
  return host.Close() && provider.owner_ok && provider.cancellations == 1 && provider.releases == 2 && provider.closes == 1;
}
bool Startup(V8Platform& environment, FakeResourceProvider::Mode mode) {
  FakeResourceProvider provider; provider.mode = mode;
  V8Runtime host(environment.Acquire(), TestBindingPlan()); Load load;
  if (!host.Run([&](auto& entered) {
    const auto page = MakeTestPage(entered);
    const auto callbacks = provider.Callbacks();
    return pyv8c_resource_provider_install(entered.runtime(), &callbacks) == 0 && Start(entered, page, load);
  })) return false;
  Reply reply;
  if (mode == FakeResourceProvider::Mode::Inline) {
    if (pyv8c_waiter_take(load.value.dispatch.waiter, 0, &reply.value) != 12) return false;
    TaskRun task{}; if (host.RunOneTask(0, &task) != 0) return false;
  }
  const auto expected = mode == FakeResourceProvider::Mode::Reject ? 71 : mode == FakeResourceProvider::Mode::PartialFailure ? 72 : 0;
  if (pyv8c_waiter_take(load.value.dispatch.waiter, 0, &reply.value) != 0 || reply.value.info.error != expected || !CheckEmpty(host)) return false;
  return host.Close() && provider.owner_ok && provider.closes == 1 && provider.Pending() == 0;
}
bool Shutdown(V8Platform& environment, bool fail_cleanup) {
  FakeResourceProvider provider;
  auto host = std::make_unique<V8Runtime>(environment.Acquire(), TestBindingPlan()); Load load;
  if (!host->Run([&](auto& entered) {
    const auto page = MakeTestPage(entered);
    const auto callbacks = provider.Callbacks();
    return pyv8c_resource_provider_install(entered.runtime(), &callbacks) == 0 && Start(entered, page, load);
  })) return false;
  if (fail_cleanup) { provider.cancel_error = 81; provider.release_error = 82; provider.close_error = 83; }
  auto port = provider.ClonePort(1); std::barrier start(2); bool posted_ok = false;
  std::jthread worker([&] {
    start.arrive_and_wait(); const auto status = pyv8c_port_finish(port.get(), 0, nullptr, 0);
    posted_ok = status == 0 || status == 4;
  });
  start.arrive_and_wait(); const bool closed = host->Close();
  ResourceStats stats{}; const auto diagnostic = host->ResourceState(&stats);
  host.reset(); worker.join();
  Reply cancelled;
  return closed == !fail_cleanup && diagnostic == 0 && stats.active == 0 &&
      stats.cleanup_failures == (fail_cleanup ? 3 : 0) && (!fail_cleanup || stats.last_error == 83) &&
      pyv8c_waiter_take(load.value.dispatch.waiter, 0, &cancelled.value) == 0 &&
      cancelled.value.info.reason == static_cast<std::uint32_t>(CancelReason::RuntimeClosed) &&
      posted_ok && pyv8c_port_cancel(port.get()) == 4 && provider.Pending() == 0 &&
      provider.owner_ok && provider.cancellations == 1 && provider.releases == 1 && provider.closes == 1;
}
}
bool ExerciseResources(V8Platform& environment) {
  for (int n = 0; n < 5; ++n) {
    if (!Delivery(environment) || !Shutdown(environment, false) || !Shutdown(environment, true)) {
      std::cerr << "Resource provider lifecycle failed in round " << n << '\n'; return false;
    }
  }
  for (auto mode : {FakeResourceProvider::Mode::Inline, FakeResourceProvider::Mode::Reject, FakeResourceProvider::Mode::PartialFailure})
    if (!Startup(environment, mode)) { std::cerr << "Resource provider startup failed\n"; return false; }
  return true;
}
}
