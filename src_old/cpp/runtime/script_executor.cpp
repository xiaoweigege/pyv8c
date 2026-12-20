#include "runtime/script_executor.h"
#include "runtime/realm_registry.h"
#include "runtime/watchdog.h"
#include <algorithm>
#include <stdexcept>

namespace {
using Clock = std::chrono::steady_clock;
using Reason = ExecutionControlReason;

v8::MaybeLocal<v8::String> Decode(v8::Isolate* isolate, std::string_view text) {
  if (text.size() > v8::String::kMaxLength) return {};
  return v8::String::NewFromUtf8(isolate, text.empty() ? "" : text.data(),
                                 v8::NewStringType::kNormal, static_cast<int>(text.size()));
}

struct ActiveScript {
  std::uint64_t& agent;
  ~ActiveScript() {
    agent = 0;
  }
};
}  // namespace

ScriptExecutor::ScriptExecutor(Runtime* runtime, RealmRegistry& registry)
    : runtime_(runtime), registry_(registry), watchdog_(Watchdog::Acquire()) {
  if (pyv8c_execution_control_create(runtime_, &control_))
    throw std::runtime_error("cannot create execution control");
}
ScriptExecutor::~ScriptExecutor() { pyv8c_execution_control_destroy(control_); }

v8::MaybeLocal<v8::Value> ScriptExecutor::CompileAndRun(v8::Local<v8::Context> context,
    v8::Local<v8::String> source, v8::ScriptOrigin* origin) {
  v8::Local<v8::Script> script;
  if (!v8::Script::Compile(context, source, origin).ToLocal(&script)) return {};
  return script->Run(context);
}

HostOutcome ScriptExecutor::Classic(v8::Local<v8::Context> context, const HostActionView& input) {
  auto* isolate = v8::Isolate::GetCurrent();
  v8::TryCatch errors(isolate);
  errors.SetVerbose(true);
  v8::Local<v8::String> source, url;
  if (!Decode(isolate, {input.source.len ? input.source.data : "", input.source.len}).ToLocal(&source) ||
      !Decode(isolate, {input.url.len ? input.url.data : "", input.url.len}).ToLocal(&url))
    return errors.HasTerminated() ? HostOutcome::Terminated : HostOutcome::HostFailure;
  v8::ScriptOrigin origin(url);
  if (!CompileAndRun(context, source, &origin).IsEmpty()) return HostOutcome::Completed;
  if (errors.HasTerminated()) return HostOutcome::Terminated;
  return errors.HasCaught() ? HostOutcome::Exception : HostOutcome::HostFailure;
}

ExecutionControlReason ScriptExecutor::Run(v8::Local<v8::Context> context, std::uint64_t realm,
    Input input, std::uint64_t deadline, const ExecutionControl* control, ExecutionResult& result) {
  if (!control) control = control_;
  if (Active()) {
    result.status = static_cast<int>(RuntimeStatus::InvalidArgument);
    return Reason::None;
  }
  const auto before = static_cast<Reason>(pyv8c_execution_control_reason(control));
  if (before != Reason::None) {
    result.state = ExecutionState::Terminated;
    result.status = static_cast<int>(RuntimeStatus::Closed);
    return before;
  }
  const auto document = registry_.Document(realm);
  auto* isolate = v8::Isolate::GetCurrent();
  auto end = Clock::time_point::max();
  if (deadline) {
    const auto start = Clock::now();
    std::uint64_t now = 0;
    result.status = pyv8c_operation_now_ns(runtime_, &now);
    if (result.status) return Reason::None;
    if (now >= deadline) {
      result.state = ExecutionState::Terminated;
      result.status = static_cast<int>(RuntimeStatus::TimedOut);
      return Reason::None;
    }
    const auto limit = std::chrono::duration_cast<std::chrono::nanoseconds>(end - start);
    end = start + std::chrono::nanoseconds(std::min<std::uint64_t>(deadline - now, limit.count()));
  }
  ActiveScript active{agent_};
  agent_ = registry_.Agent(realm);
  auto* inspector = registry_.inspector();
  Watchdog::Ticket budget(*watchdog_, isolate, end, control, inspector ? inspector->control().get() : nullptr);
  v8::HandleScope handles(isolate);
  v8::Context::Scope scope(context);
  v8::TryCatch errors(isolate);
  v8::Local<v8::String> text;
  v8::Local<v8::Value> value;
  bool success = input.callback.IsEmpty()
      ? Decode(isolate, input.source).ToLocal(&text) && CompileAndRun(context, text).ToLocal(&value)
      : input.callback->Call(context, v8::Undefined(isolate), 0, nullptr).ToLocal(&value);
  if (success) {
    // Conversion can invoke user JS; it belongs to the same operation/budget.
    v8::Local<v8::String> converted;
    success = value->ToString(context).ToLocal(&converted);
    if (success) {
      v8::String::Utf8Value bytes(isolate, converted);
      if (*bytes) result.value.assign(*bytes, bytes.length()); else success = false;
    }
  }
  const bool terminated_before_checkpoint = errors.HasTerminated() || isolate->IsExecutionTerminating();
  const auto observed_control = pyv8c_execution_control_reason(control);
  if (!terminated_before_checkpoint && !observed_control && pyv8c_document_validate(runtime_, document) == 0) {
    // Ordinary script errors still clean up their queued microtasks.
    registry_.Queue(agent_)->PerformCheckpoint(isolate);
  }
  const auto interrupt = budget.Stop();
  const auto reason = interrupt ? interrupt : observed_control;
  const bool expired = reason == 3;
  const bool terminated = reason || errors.HasTerminated() || isolate->IsExecutionTerminating();
  if (terminated) {
    result.state = ExecutionState::Terminated;
    result.status = static_cast<int>(expired ? RuntimeStatus::TimedOut : reason ? RuntimeStatus::Closed : RuntimeStatus::Panic);
    isolate->CancelTerminateExecution();
  } else if (!success) {
    result.state = ExecutionState::Exception;
    result.status = static_cast<int>(RuntimeStatus::InvalidArgument);
    // Do not call an arbitrary exception's toString after leaving its budget.
    if (!errors.Message().IsEmpty()) {
      v8::String::Utf8Value message(isolate, errors.Message()->Get());
      if (*message) result.error.assign(*message, message.length());
    }
  } else {
    result.state = ExecutionState::Completed;
    result.status = 0;
  }
  if (result.status) result.value.clear();
  return expired ? Reason::None : static_cast<Reason>(reason);
}

bool ScriptExecutor::CanRunCallback(v8::Local<v8::Context> context) const {
  if (context.IsEmpty() || v8::Isolate::GetCurrent()->IsExecutionTerminating()) return false;
  return registry_.Find(context) || (Active() && registry_.AgentForContext(context) == agent_);
}

v8::MaybeLocal<v8::Value> ScriptExecutor::Call(v8::Local<v8::Context> context, v8::Local<v8::Function> function,
    v8::Local<v8::Value> receiver, int argc, v8::Local<v8::Value>* argv) {
  if (!Active() || context.IsEmpty() || function.IsEmpty() || receiver.IsEmpty() || argc < 0 ||
      (argc && !argv) || !CanRunCallback(context)) return {};
  return function->Call(context, receiver, argc, argv);
}
bool ScriptExecutor::Enqueue(v8::Local<v8::Function> function) {
  auto* isolate = v8::Isolate::GetCurrent();
  if (function.IsEmpty() || isolate->IsExecutionTerminating()) return false;
  v8::Local<v8::Context> creation;
  if (!function->GetCreationContext().ToLocal(&creation)) return false;
  const auto agent = registry_.AgentForContext(creation);
  if (!agent) return false;
  registry_.Queue(agent)->EnqueueMicrotask(isolate, function);
  return true;
}
