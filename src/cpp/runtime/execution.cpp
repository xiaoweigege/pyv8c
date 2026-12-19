#include "runtime/callback_registry.h"
#include "runtime/operation_reply.h"
#include "runtime/v8_runtime.h"

ExecutionResult V8Runtime::Evaluate(std::uint64_t realm, const char* source, std::uint64_t deadline) {
  const auto status = EntryStatus();
  if (status) return {ExecutionState::Rejected, status};
  auto context = GetRealm(realm);
  if (context.IsEmpty()) return {ExecutionState::Rejected, static_cast<int>(RuntimeStatus::StaleDocument)};
  return Evaluate(context, source, deadline);
}

ExecutionResult V8Runtime::Evaluate(v8::Local<v8::Context> context, const char* source, std::uint64_t deadline) {
  ExecutionResult result;
  result.status = EntryStatus();
  if (result.status) return result;
  if (!source || executor_->Active() || context.IsEmpty()) {
    result.status = static_cast<int>(RuntimeStatus::InvalidArgument); return result;
  }
  const auto realm = FindRealm(context);
  if (!realm) { result.status = static_cast<int>(RuntimeStatus::StaleDocument); return result; }
  const auto document = registry_->Document(realm);
  const OperationOptions options{document.page, document, deadline, nullptr, 0,
      static_cast<std::uint32_t>(OperationKind::Embedder), kOperationDocumentBound};
  result.status = SubmitOperation(options, &result.operation);
  if (result.status) return result;
  return RunOperation(context, realm, {source}, result.operation, deadline, true);
}

ExecutionResult V8Runtime::RunOperation(v8::Local<v8::Context> context, std::uint64_t realm,
    ScriptExecutor::Input input, OperationHandle operation, std::uint64_t deadline, bool consume,
    const ExecutionControl* control) {
  ExecutionResult result;
  result.operation = operation;
  const auto document = registry_->Document(realm);
  const auto agent = registry_->Agent(realm);
  struct Ticket {
    V8Runtime& host;
    OperationHandle operation;
    bool consumed = false;
    bool take;
    ~Ticket() {
      if (consumed) return;
      host.FinishOperation(operation, static_cast<int>(RuntimeStatus::Panic), nullptr, 0);
      ScopedOperationReply reply;
      if (take) host.TakeOperation(operation, &reply);
    }
  } ticket{*this, result.operation, false, consume};
  const auto reason = executor_->Run(context, realm, input, deadline, control, result);
  if (result.state != ExecutionState::Terminated && !pyv8c_document_validate(runtime_, document))
    callbacks_->ScheduleRejections(agent);
  if (reason != ExecutionControlReason::None) {
    if (reason == ExecutionControlReason::CloseRequested) pyv8c_execution_acknowledge_close(runtime_);
    else CancelOperation(operation);
    if (consume) { ScopedOperationReply reply; TakeOperation(operation, &reply); }
    ticket.consumed = true; return result;
  }
  const auto& payload = !consume && result.status ? result.error : result.value;
  const auto finish = FinishOperation(result.operation, result.status,
      reinterpret_cast<const std::uint8_t*>(payload.data()), payload.size());
  if (!consume) { ticket.consumed = true; return result; }
  ScopedOperationReply reply;
  const auto take = TakeOperation(result.operation, &reply);
  ticket.consumed = take != static_cast<int>(RuntimeStatus::Pending);
  if (take || finish) {
    // Deadline reconciliation can settle the operation before Finish.
    if (!take && reply.info.reason == static_cast<std::uint32_t>(CancelReason::Deadline)) {
      result.state = ExecutionState::Terminated; result.status = static_cast<int>(RuntimeStatus::TimedOut); result.value.clear();
    } else {
      result.state = ExecutionState::Rejected;
      result.status = take ? take : reply.info.error ? reply.info.error : finish;
      result.value.clear();
    }
  }
  return result;
}

v8::MaybeLocal<v8::Value> V8Runtime::Call(v8::Local<v8::Context> context, v8::Local<v8::Function> function,
    v8::Local<v8::Value> receiver, int argc, v8::Local<v8::Value>* argv) {
  if (!IsEntered()) return {};
  return executor_->Call(context, function, receiver, argc, argv);
}
bool V8Runtime::EnqueueMicrotask(v8::Local<v8::Function> function) {
  return IsEntered() && executor_->Enqueue(function);
}

std::int32_t V8Runtime::PrepareEvaluation(std::uint64_t realm, std::uint64_t deadline, EvaluationHandles* out) {
  const auto status = EntryStatus();
  if (status) return status;
  if (GetRealm(realm).IsEmpty()) return static_cast<int>(RuntimeStatus::StaleDocument);
  const auto document = registry_->Document(realm);
  const OperationOptions options{document.page, document, deadline, nullptr, 0,
      static_cast<std::uint32_t>(OperationKind::Embedder), kOperationDocumentBound};
  return pyv8c_evaluation_prepare(runtime_, &options, realm, out);
}
std::int32_t V8Runtime::PrepareCallback(std::uint64_t realm, std::uint64_t deadline, EvaluationHandles* out) {
  const auto status = EntryStatus();
  if (status) return status;
  if (GetRealm(realm).IsEmpty()) return static_cast<int>(RuntimeStatus::StaleDocument);
  const auto document = registry_->Document(realm);
  const OperationOptions options{document.page, document, deadline, nullptr, 0,
      static_cast<std::uint32_t>(OperationKind::Embedder), kOperationDocumentBound};
  return pyv8c_callback_prepare(runtime_, &options, realm, out);
}
std::int32_t V8Runtime::ExecuteTask(void* data, const EvaluationView* task) {
  auto& host = *static_cast<V8Runtime*>(data);
  std::int32_t status = static_cast<int>(RuntimeStatus::Panic);
  try {
    const bool entered = host.Run([&](auto& owner) {
      auto context = owner.GetRealm(task->realm);
      if (context.IsEmpty()) { status = static_cast<int>(RuntimeStatus::StaleDocument); return true; }
      if (task->reserved != 0 || task->kind > static_cast<std::uint32_t>(ExecutionTaskKind::Callback)) {
        status = static_cast<int>(RuntimeStatus::InvalidArgument); return true;
      }
      const std::string_view source(task->source_len ? reinterpret_cast<const char*>(task->source) : "",
                                    task->source_len);
      auto callback = owner.callbacks_->Find(task->operation.id);
      if (task->kind == static_cast<std::uint32_t>(ExecutionTaskKind::Callback) && callback.IsEmpty()) {
        status = static_cast<int>(RuntimeStatus::StaleDocument); return true;
      }
      const auto result = owner.RunOperation(context, task->realm, {source, callback}, task->operation,
                                             task->deadline_ns, false, task->control);
      status = result.status;
      return true;
    });
    if (!entered) return static_cast<int>(RuntimeStatus::InvalidArgument);
  } catch (...) { return static_cast<int>(RuntimeStatus::Panic); }
  return status;
}

std::int32_t V8Runtime::CreateExecutionControl(ExecutionControl** out) {
  return Forward(pyv8c_execution_control_create, out);
}

std::int32_t V8Runtime::QueueCallback(std::uint64_t realm, v8::Local<v8::Function> callback,
                                       std::uint64_t deadline) {
  if (!IsEntered()) return static_cast<int>(RuntimeStatus::InvalidArgument);
  return callbacks_->Queue(realm, callback, deadline);
}
