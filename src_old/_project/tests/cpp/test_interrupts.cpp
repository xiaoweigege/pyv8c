#include "test_support.h"
#include "web/web_session.h"
#include <chrono>
#include <memory>
#include <semaphore>
#include <thread>
#include <iostream>

namespace pyv8c::tests {
namespace {
struct Command {
  EvaluationHandles value{};
  ~Command() { pyv8c_evaluation_destroy(value.command); pyv8c_waiter_destroy(value.waiter); }
  bool Post(const char* text) { return pyv8c_evaluation_post(value.command,
      reinterpret_cast<const std::uint8_t*>(text), std::char_traits<char>::length(text)) == 0; }
};
struct Reply { OperationReply value{}; ~Reply() { pyv8c_operation_reply_free(&value); } };
struct ControlDelete { void operator()(ExecutionControl* c) const { pyv8c_execution_control_destroy(c); } };
void Entered(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto* signal=static_cast<std::binary_semaphore*>(info.Data().As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault));
  signal->release();
}
bool Install(V8Runtime& host, std::uint64_t realm, std::binary_semaphore& signal) {
  auto context=host.GetRealm(realm); v8::Context::Scope scope(context);
  auto data=v8::External::New(host.isolate(),&signal,v8::kExternalPointerTypeTagDefault);
  return context->Global()->Set(context,v8::String::NewFromUtf8Literal(host.isolate(),"entered"),
      v8::Function::New(context,Entered,data).ToLocalChecked()).FromMaybe(false);
}
bool Prepare(V8Runtime& host, std::uint64_t realm, Command& command) {
  std::uint64_t now=0;
  return host.OperationTime(&now) == 0 && host.PrepareEvaluation(realm,now+2'000'000'000,&command.value) == 0;
}
bool CancelRunning(V8Runtime& host, std::uint64_t realm, std::binary_semaphore& signal, const char* source) {
  Command command;
  if (!host.Run([&](auto& owner) { return Prepare(owner,realm,command); }) || !command.Post(source)) return false;
  bool cancelled=false;
  std::jthread worker([&] {
    if (signal.try_acquire_for(std::chrono::seconds(1))) cancelled=pyv8c_evaluation_cancel(command.value.command) == 0;
  });
  TaskRun task{}; const auto status=host.RunOneTask(0,&task); worker.join();
  Reply reply;
  if (status || task != TaskRun::Executed || !cancelled || pyv8c_waiter_take(command.value.waiter,0,&reply.value) != 0 ||
      reply.value.info.state != static_cast<std::uint32_t>(OperationState::Cancelled) ||
      reply.value.info.reason != static_cast<std::uint32_t>(CancelReason::Explicit) || reply.value.info.error != 0) return false;
  // This old command's cancellation is never allowed to reach a new ticket.
  Command next;
  if (!host.Run([&](auto& owner) { return Prepare(owner,realm,next); }) ||
      !next.Post("(()=>{entered();const end=Date.now()+30;while(Date.now()<end){};return 'next'})()")) return false;
  bool late_rejected=false;
  std::jthread late([&] {
    if (signal.try_acquire_for(std::chrono::seconds(1))) late_rejected=pyv8c_evaluation_cancel(command.value.command) == 13;
  });
  const auto next_status=host.RunOneTask(0,&task); late.join(); Reply next_reply;
  return next_status == 0 && late_rejected && pyv8c_waiter_take(next.value.waiter,0,&next_reply.value) == 0 &&
      next_reply.value.info.state == static_cast<std::uint32_t>(OperationState::Completed);
}
bool NaturalRace(V8Runtime& host, std::uint64_t realm, std::binary_semaphore& signal) {
  Command command;
  if (!host.Run([&](auto& owner) { return Prepare(owner,realm,command); }) || !command.Post("entered(); 'done'")) return false;
  bool request_ok=false;
  std::jthread worker([&] {
    if (signal.try_acquire_for(std::chrono::seconds(1))) {
      const auto status=pyv8c_evaluation_cancel(command.value.command); request_ok=status == 0 || status == 13;
    }
  });
  TaskRun task{}; const auto status=host.RunOneTask(0,&task); worker.join(); Reply reply;
  if (status || !request_ok || pyv8c_waiter_take(command.value.waiter,0,&reply.value) != 0) return false;
  return reply.value.info.state == static_cast<std::uint32_t>(OperationState::Completed) ||
      (reply.value.info.state == static_cast<std::uint32_t>(OperationState::Cancelled) &&
       reply.value.info.reason == static_cast<std::uint32_t>(CancelReason::Explicit));
}
bool CloseRunning(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan()); std::unique_ptr<WebSession> dom; TestPage page;
  std::binary_semaphore signal(0); Command command; ExecutionControl* raw=nullptr;
  if (!host.Run([&](auto& owner) {
    page=MakeTestPage(owner); dom=std::make_unique<WebSession>(owner);
    return dom->Install(owner.GetRealm(page.realm)) && Install(owner,page.realm,signal) &&
        owner.CreateExecutionControl(&raw) == 0 && Prepare(owner,page.realm,command);
  })) return false;
  std::unique_ptr<ExecutionControl,ControlDelete> control(raw);
  if (!command.Post("document.body.id='before-close'; entered(); while(true){}; document.body.id='after-close'")) return false;
  bool requested=false;
  std::jthread worker([&] {
    if (signal.try_acquire_for(std::chrono::seconds(1))) requested=pyv8c_execution_request_close(control.get()) == 0;
  });
  TaskRun task{}; const auto status=host.RunOneTask(0,&task); worker.join(); Reply reply;
  const bool stopped=status == 0 && task == TaskRun::CloseRequested && requested &&
      pyv8c_waiter_take(command.value.waiter,0,&reply.value) == 0 &&
      reply.value.info.reason == static_cast<std::uint32_t>(CancelReason::RuntimeClosed);
  const bool lease_blocked=!host.Close();
  bool refused=false;
  host.Run([&](auto& owner) {
    refused=owner.Evaluate(page.realm,"'must not execute'").status == static_cast<int>(RuntimeStatus::Closed);
    dom.reset(); return true;
  });
  return stopped && lease_blocked && refused && host.Close() && pyv8c_execution_request_close(control.get()) == 4;
}
bool CloseSynchronous(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan()); TestPage page; std::binary_semaphore signal(0);
  ExecutionControl* raw=nullptr;
  if (!host.Run([&](auto& owner) {
    page=MakeTestPage(owner);
    return Install(owner,page.realm,signal) && owner.CreateExecutionControl(&raw) == 0;
  })) return false;
  std::unique_ptr<ExecutionControl,ControlDelete> control(raw);
  bool requested=false;
  std::jthread worker([&] {
    if (signal.try_acquire_for(std::chrono::seconds(1))) requested=pyv8c_execution_request_close(control.get()) == 0;
  });
  ExecutionResult result;
  host.Run([&](auto& owner) {
    std::uint64_t now=0; owner.OperationTime(&now);
    result=owner.Evaluate(page.realm,"entered();while(true){}",now+2'000'000'000); return true;
  });
  worker.join();
  return requested && result.state == ExecutionState::Terminated &&
      result.status == static_cast<int>(RuntimeStatus::Closed) && host.Close();
}
bool WakeIdleOwner(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan()); ExecutionControl* raw=nullptr;
  if (!host.Run([&](auto& owner) { return owner.CreateExecutionControl(&raw) == 0; })) return false;
  std::unique_ptr<ExecutionControl,ControlDelete> control(raw);
  bool requested=false;
  std::jthread worker([&] { requested=pyv8c_execution_request_close(control.get()) == 0; });
  TaskRun result=TaskRun::Idle;
  const auto status=host.RunOneTask(2'000'000'000,&result); worker.join();
  return status == 0 && result == TaskRun::CloseRequested && requested && host.Close();
}
}
bool ExerciseInterrupts(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan()); TestPage page; std::binary_semaphore signal(0);
  if (!host.Run([&](auto& owner) { page=MakeTestPage(owner); return Install(owner,page.realm,signal); })) return false;
  for (int round=0;round<5;++round) {
    for (const auto* source : {"entered();while(true){};globalThis.afterInterrupt=true",
        "Promise.resolve().then(()=>{entered();while(true){}});'scheduled'",
        "({toString(){entered();while(true){}}})"}) {
      if (!CancelRunning(host,page.realm,signal,source)) { std::cerr << "Active cancellation failed round " << round << '\n'; return false; }
    }
    if (!NaturalRace(host,page.realm,signal) || !CloseRunning(environment) ||
        !CloseSynchronous(environment) || !WakeIdleOwner(environment)) return false;
  }
  if (!host.Run([&](auto& owner) {
    OperationStats ops{}; SchedulerStats queue{};
    const auto result=owner.Evaluate(page.realm,"typeof afterInterrupt");
    return result.value == "undefined" && owner.OperationsState(&ops) == 0 && owner.SchedulerState(&queue) == 0 &&
        ops.pending == 0 && ops.terminal == 0 && queue.waiters == 0 && queue.queued == 0;
  })) return false;
  return host.Close();
}
}
