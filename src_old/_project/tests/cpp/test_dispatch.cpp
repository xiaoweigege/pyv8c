#include "test_support.h"
#include <barrier>
#include <memory>
#include <thread>
#include <vector>

namespace pyv8c::tests {
namespace {
constexpr auto Code(RuntimeStatus status) { return static_cast<int>(status); }
struct Endpoint {
  OperationHandle operation{};
  DispatchHandles handles{};
  Endpoint() = default;
  Endpoint(const Endpoint&) = delete;
  ~Endpoint() { pyv8c_port_destroy(handles.port); pyv8c_waiter_destroy(handles.waiter); }
};
struct Reply {
  OperationReply value{};
  ~Reply() { pyv8c_operation_reply_free(&value); }
};
bool Watch(V8Runtime& host, const TestPage& page, OperationKind kind, Endpoint& endpoint) {
  const std::uint8_t label[] = {'t','a','s','k'};
  OperationOptions options{page.page, page.document, 0, label, sizeof(label),
      static_cast<std::uint32_t>(kind), kOperationDocumentBound};
  return host.SubmitOperation(options, &endpoint.operation) == 0 &&
      host.WatchOperation(endpoint.operation, &endpoint.handles) == 0;
}
bool ExerciseDelivery(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan());
  TestPage page;
  Endpoint resource;
  std::vector<std::unique_ptr<Endpoint>> commands;
  if (!host.Run([&](auto& entered) {
    page = MakeTestPage(entered);
    if (!Watch(entered, page, OperationKind::Resource, resource)) return false;
    for (int n = 0; n < 16; ++n) {
      auto command = std::make_unique<Endpoint>();
      if (!Watch(entered, page, OperationKind::Embedder, *command) ||
          pyv8c_port_cancel(command->handles.port) != 0) return false;
      commands.push_back(std::move(command));
    }
    TaskRun untouched = TaskRun::Deadline;
    Reply pending;
    return entered.RunOneTask(0, &untouched) == Code(RuntimeStatus::InvalidArgument) &&
        untouched == TaskRun::Deadline &&
        pyv8c_waiter_take(resource.handles.waiter, 1, &pending.value) == Code(RuntimeStatus::InvalidArgument);
  })) return false;

  bool producer_ok = false;
  std::jthread producer([&] {
    TaskRun result = TaskRun::Deadline;
    std::uint8_t bytes[] = {1, 0, 255};
    producer_ok = host.RunOneTask(0, &result) == Code(RuntimeStatus::WrongThread) &&
        pyv8c_port_finish(resource.handles.port, 0, bytes, sizeof(bytes)) == 0;
    bytes[0] = 99;
  });
  producer.join();
  if (!producer_ok) return false;
  Reply pending;
  if (pyv8c_waiter_take(resource.handles.waiter, 0, &pending.value) != Code(RuntimeStatus::Pending)) return false;
  TaskRun result = TaskRun::Idle;
  if (host.RunOneTask(0, &result) != 0 || result != TaskRun::Executed) return false;
  // A resource result cannot be starved by the embedder command backlog.
  if (host.RunOneTask(0, &result) != 0 || result != TaskRun::Executed) return false;
  Reply delivered;
  if (pyv8c_waiter_take(resource.handles.waiter, 0, &delivered.value) != 0 ||
      delivered.value.info.state != static_cast<std::uint32_t>(OperationState::Completed) ||
      delivered.value.data_len != 3 || delivered.value.data[0] != 1 || delivered.value.data[2] != 255)
    return false;
  for (int n = 1; n < 16; ++n) if (host.RunOneTask(0, &result) != 0) return false;
  for (const auto& endpoint : commands) {
    Reply cancelled;
    if (pyv8c_waiter_take(endpoint->handles.waiter, 0, &cancelled.value) != 0 ||
        cancelled.value.info.reason != static_cast<std::uint32_t>(CancelReason::Explicit)) return false;
  }
  if (!host.Run([&](auto& entered) {
    SchedulerStats scheduler{}; OperationStats operations{};
    return entered.SchedulerState(&scheduler) == 0 && scheduler.waiters == 0 && scheduler.queued == 0 &&
        entered.OperationsState(&operations) == 0 && operations.pending == 0 && operations.terminal == 0;
  })) return false;
  return host.Close();
}
bool ExerciseShutdown(V8Platform& environment) {
  // Endpoints outlive both the owner Runtime and its V8 Host.
  Endpoint pending;
  auto host = std::make_unique<V8Runtime>(environment.Acquire(), TestBindingPlan());
  if (!host->Run([&](auto& entered) {
    const auto page = MakeTestPage(entered);
    return Watch(entered, page, OperationKind::Resource, pending);
  })) return false;
  std::barrier start(3);
  bool posted_ok = true, waited_ok = false;
  std::jthread producer([&] {
    start.arrive_and_wait();
    for (int n = 0; n < 64; ++n) {
      const auto status = pyv8c_port_finish(pending.handles.port, 0, nullptr, 0);
      if (status == Code(RuntimeStatus::Closed)) break;
      if (status != 0) { posted_ok = false; break; }
    }
  });
  std::jthread consumer([&] {
    start.arrive_and_wait();
    Reply reply;
    waited_ok = pyv8c_waiter_take(pending.handles.waiter, 2'000'000'000, &reply.value) == 0 &&
        reply.value.info.reason == static_cast<std::uint32_t>(CancelReason::RuntimeClosed);
  });
  start.arrive_and_wait();
  const bool closed = host->Close();
  host.reset();
  producer.join(); consumer.join();
  return closed && posted_ok && waited_ok &&
      pyv8c_port_cancel(pending.handles.port) == Code(RuntimeStatus::Closed);
}
}
bool ExerciseDispatch(V8Platform& environment) {
  for (int round = 0; round < 5; ++round)
    if (!ExerciseDelivery(environment) || !ExerciseShutdown(environment)) return false;
  return true;
}
}
