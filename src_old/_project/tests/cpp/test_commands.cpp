#include "test_support.h"
#include <barrier>
#include <iostream>
#include <thread>

namespace pyv8c::tests {
namespace {
struct Command {
  EvaluationHandles handles{};
  ~Command() { pyv8c_evaluation_destroy(handles.command); pyv8c_waiter_destroy(handles.waiter); }
  bool Post(const char* text) {
    return pyv8c_evaluation_post(handles.command, reinterpret_cast<const std::uint8_t*>(text),
        std::char_traits<char>::length(text)) == 0;
  }
};
struct Reply { OperationReply value{}; ~Reply() { pyv8c_operation_reply_free(&value); } };
bool Result(Command& command, const char* expected, std::int32_t error = 0, CancelReason reason = CancelReason::None) {
  Reply reply;
  const auto status = pyv8c_waiter_take(command.handles.waiter, 0, &reply.value);
  const std::string body(reply.value.data_len ? reinterpret_cast<const char*>(reply.value.data) : "", reply.value.data_len);
  if (status || reply.value.info.error != error || reply.value.info.reason != static_cast<std::uint32_t>(reason) || body != expected ||
      reply.value.info.operation.id != command.handles.operation.id) {
    std::cerr << "Command result mismatch: status=" << status << " error=" << reply.value.info.error << " body=" << body << '\n'; return false;
  }
  return true;
}
bool Pump(V8Runtime& host) {
  TaskRun task{}; return host.RunOneTask(0, &task) == 0 && task == TaskRun::Executed;
}
bool Empty(V8Runtime& host) {
  return host.Run([](auto& entered) {
    OperationStats ops{}; SchedulerStats queue{};
    return entered.OperationsState(&ops) == 0 && entered.SchedulerState(&queue) == 0 &&
        ops.pending == 0 && ops.terminal == 0 && ops.submitted == ops.consumed && queue.queued == 0 && queue.waiters == 0;
  });
}
bool ExerciseCallbackBatch(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan());
  int calls = 0;
  v8::Global<v8::Function> weak;
  TestPage page;
  constexpr int batch = 64;
  auto enqueue = [&](V8Runtime& owner) {
    page = MakeTestPage(owner);
    auto context = owner.GetRealm(page.realm);
    v8::Context::Scope scope(context);
    auto fn = v8::Function::New(context, [](const v8::FunctionCallbackInfo<v8::Value>& info) {
      ++*static_cast<int*>(info.Data().As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault));
    }, v8::External::New(owner.isolate(), &calls, v8::kExternalPointerTypeTagDefault)).ToLocalChecked();
    weak.Reset(owner.isolate(), fn);
    weak.SetWeak();
    for (int i = 0; i < batch; ++i) if (owner.QueueCallback(page.realm, fn)) return false;
    return true;
  };
  auto released = [&](V8Runtime& owner) {
    owner.isolate()->LowMemoryNotification();
    return weak.IsEmpty();
  };
  if (!host.Run(enqueue)) return false;
  for (int i = 0; i < batch; ++i) if (!Pump(host) || calls != i + 1) return false;
  if (!Empty(host) || !host.Run(released) || !host.Run(enqueue)) return false;
  // One replacement settles all subscriptions. No additional task pump is needed.
  if (!host.Run([&](auto& owner) {
    DocumentToken next{};
    return !owner.ReplaceDocument(page.document, &next) &&
        owner.QueueCallback(page.realm, weak.Get(owner.isolate())) == static_cast<int>(RuntimeStatus::StaleDocument);
  }) || !host.Run(released) || !Empty(host) || !host.Run(enqueue)) return false;
  weak.Reset();
  // Runtime close delivers the remaining notifications after registry teardown.
  return host.Close() && host.Close() && calls == batch;
}

bool ExerciseRound(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan()); TestPage page;
  Command first, second, cancelled, failure;
  DispatchHandles resource{};
  if (!host.Run([&](auto& entered) {
    page = MakeTestPage(entered);
    for (auto* command : {&first, &second, &cancelled, &failure})
      if (entered.PrepareEvaluation(page.realm, 0, &command->handles) != 0) return false;
    OperationOptions opts{page.page, page.document, 0, nullptr, 0, static_cast<std::uint32_t>(OperationKind::Resource), kOperationDocumentBound};
    OperationHandle op{};
    return entered.SubmitOperation(opts, &op) == 0 && entered.WatchOperation(op, &resource) == 0;
  })) return false;
  bool posted = false;
  std::jthread producer([&] {
    posted = first.Post("globalThis.order=['one']; Promise.resolve().then(()=>order.push('micro')); 'first'") &&
        second.Post("order.join(',')") && cancelled.Post("globalThis.shouldNotRun=true") &&
        pyv8c_evaluation_cancel(cancelled.handles.command) == 0 && failure.Post("throw Error('queued failure')") &&
        pyv8c_port_cancel(resource.port) == 0;
  }); producer.join();
  if (!posted || !Pump(host) || !Result(first,"first") || !Pump(host)) return false;
  // Resource source wins the second turn despite the JS command backlog.
  Reply resource_reply;
  const auto resource_status = pyv8c_waiter_take(resource.waiter, 0, &resource_reply.value);
  pyv8c_port_destroy(resource.port); pyv8c_waiter_destroy(resource.waiter);
  if (resource_status || resource_reply.value.info.reason != static_cast<std::uint32_t>(CancelReason::Explicit)) return false;
  if (!Pump(host) || !Result(second,"one,micro") || !Pump(host) ||
      !Result(cancelled,"",0,CancelReason::Explicit) || !Pump(host)) return false;
  Reply error;
  if (pyv8c_waiter_take(failure.handles.waiter,0,&error.value) != 0 || error.value.info.state != static_cast<std::uint32_t>(OperationState::Failed) ||
      error.value.info.error != static_cast<int>(RuntimeStatus::InvalidArgument) || !error.value.data_len ||
      std::string(reinterpret_cast<const char*>(error.value.data),error.value.data_len).find("queued failure") == std::string::npos) return false;
  if (!Empty(host)) return false;

  Command expires, infinite, next;
  if (!host.Run([&](auto& entered) {
    std::uint64_t now=0; entered.OperationTime(&now);
    if (entered.PrepareEvaluation(page.realm,now+50'000'000,&expires.handles) != 0 || !expires.Post("globalThis.expiredRan=true")) return false;
    // Hold the owner with an explicit workload; no fixed sleep or thread timing
    // assumption is used to infer that the queued budget has expired.
    const auto result=entered.Evaluate(page.realm,"(()=>{const end=Date.now()+80; while(Date.now()<end){}; return typeof shouldNotRun})()");
    return result.state == ExecutionState::Completed && result.value == "undefined";
  }) || !Result(expires,"",static_cast<int>(RuntimeStatus::TimedOut),CancelReason::Deadline)) return false;
  if (!host.Run([&](auto& entered) {
    const auto result=entered.Evaluate(page.realm,"typeof expiredRan");
    std::uint64_t now=0; entered.OperationTime(&now);
    return result.value == "undefined" && entered.PrepareEvaluation(page.realm,now+30'000'000,&infinite.handles) == 0 &&
        entered.PrepareEvaluation(page.realm,0,&next.handles) == 0;
  }) || !infinite.Post("while(true){}") || !next.Post("'recovered'") || !Pump(host) ||
      !Result(infinite,"",static_cast<int>(RuntimeStatus::TimedOut),CancelReason::Deadline) ||
      !Pump(host) || !Result(next,"recovered") || !Empty(host)) return false;

  Command stale;
  if (!host.Run([&](auto& entered) {
    if (entered.PrepareEvaluation(page.realm,0,&stale.handles) != 0 || !stale.Post("'stale success'")) return false;
    DocumentToken next{}; return entered.ReplaceDocument(page.document,&next) == 0;
  }) || !Result(stale,"",static_cast<int>(RuntimeStatus::StaleDocument),CancelReason::DocumentReplaced) || !Empty(host)) return false;
  Command pending;
  if (!host.Run([&](auto& entered) {
    const auto fresh=MakeTestPage(entered);
    return entered.PrepareEvaluation(fresh.realm,0,&pending.handles) == 0 && pending.Post("'closed success'");
  })) return false;
  std::barrier start(2); bool notified=false;
  std::jthread waiter([&] {
    start.arrive_and_wait(); Reply reply;
    notified=pyv8c_waiter_take(pending.handles.waiter,2'000'000'000,&reply.value) == 0 &&
        reply.value.info.reason == static_cast<std::uint32_t>(CancelReason::RuntimeClosed);
  });
  start.arrive_and_wait(); const bool closed=host.Close(); waiter.join();
  return closed && notified;
}
}
bool ExerciseCommands(V8Platform& environment) {
  for (int round=0;round<5;++round) if (!ExerciseRound(environment) || !ExerciseCallbackBatch(environment)) {
    std::cerr << "Queued JS command fixture failed in round " << round << '\n'; return false;
  }
  return true;
}
}
