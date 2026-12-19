#include "runtime/callback_registry.h"
#include "web/bindings/adapters.h"
#include "event_abi.h"
#include "runtime/operation_reply.h"
#include "runtime/v8_runtime.h"
#include <iostream>

std::int32_t CallbackRegistry::Queue(std::uint64_t realm, v8::Local<v8::Function> callback,
                                     std::uint64_t deadline) {
  if (callback.IsEmpty()) return static_cast<int>(RuntimeStatus::InvalidArgument);
  EvaluationHandles handles{};
  auto status = host_.PrepareCallback(realm, deadline, &handles);
  if (status) return status;
  std::unique_ptr<EvaluationPort, decltype(&pyv8c_evaluation_destroy)> command(handles.command, pyv8c_evaluation_destroy);
  Task task;
  task.waiter.reset(handles.waiter);
  task.function.Reset(host_.isolate(), callback);
  const auto id = handles.operation.id;
  try {
    auto token = completions_.NewToken(id);
    tasks_.emplace(id, std::move(task));
    status = CompletionToken::Bind(handles.waiter, std::move(token));
    if (!status) status = pyv8c_callback_post(command.get());
  } catch (...) {
    status = static_cast<int>(RuntimeStatus::Panic);
  }
  if (status) {
    host_.CancelOperation(handles.operation);
    tasks_.erase(id);
    completions_.Drain(ready_);
  }
  return status;
}

v8::Local<v8::Function> CallbackRegistry::Find(std::uint64_t id) const {
  auto it = tasks_.find(id);
  return it == tasks_.end() ? v8::Local<v8::Function>() : it->second.function.Get(host_.isolate());
}

void CallbackRegistry::Collect() {
  if (!tasks_.empty()) completions_.Drain(ready_);
  for (auto id : ready_) {
    auto it = tasks_.find(id);
    if (it == tasks_.end()) continue;  // Rollback may have canceled a subscribed operation.
    ScopedOperationReply reply;
    const auto status = pyv8c_waiter_take(it->second.waiter.get(), 0, &reply);
    if (status || reply.info.state == static_cast<std::uint32_t>(OperationState::Failed))
      std::cerr << "Native callback failed: operation=" << id << " status=" << (status ? status : reply.info.error) << '\n';
    tasks_.erase(it);
  }
  ready_.clear();
  for (auto it = rejections_.begin(); it != rejections_.end();) {
    if (it->second.promise.IsEmpty() ||
        pyv8c_rejection_advance(&it->second.phase, RejectionSignal::Collect) == RejectionAction::Release || host_.GetRealm(it->second.realm).IsEmpty())
      it = rejections_.erase(it);
    else ++it;
  }
}

void CallbackRegistry::PromiseRejected(v8::PromiseRejectMessage message) {
  auto* isolate = v8::Isolate::GetCurrent();
  auto* host = static_cast<V8Runtime*>(isolate->GetData(0));
  if (!host || !host->IsEntered()) return;
  auto& registry = *host->callbacks_;
  if (message.GetEvent() == v8::kPromiseHandlerAddedAfterReject) {
    for (auto& [id, rejection] : registry.rejections_)
      if (!rejection.promise.IsEmpty() && rejection.promise.Get(isolate) == message.GetPromise()) {
        pyv8c_rejection_advance(&rejection.phase, RejectionSignal::Catch);
        if (rejection.promise.IsWeak()) rejection.promise.ClearWeak();
        break;
      }
    return;
  }
  if (message.GetEvent() != v8::kPromiseRejectWithNoHandler) return;
  v8::Local<v8::Context> context;
  if (!message.GetPromise()->GetCreationContext().ToLocal(&context)) return;
  const auto realm = host->FindRealm(context);
  if (!realm || registry.next_rejection_ == UINT64_MAX) return;
  auto& rejection = registry.rejections_[++registry.next_rejection_];
  rejection.realm = realm;
  rejection.promise.Reset(isolate, message.GetPromise());
}

void CallbackRegistry::ScheduleRejections(std::uint64_t agent) {
  for (auto& [id, rejection] : rejections_) {
    auto context = host_.GetRealm(rejection.realm);
    if (context.IsEmpty() || host_.AgentForContext(context) != agent || rejection.promise.IsEmpty()) continue;
    if (pyv8c_rejection_advance(&rejection.phase, RejectionSignal::Checkpoint) != RejectionAction::Queue) continue;
    v8::Context::Scope scope(context);
    v8::Local<v8::Function> callback;
    auto identity = v8::BigInt::NewFromUnsigned(host_.isolate(), id);
    if (!v8::Function::New(context, NotifyRejection, identity).ToLocal(&callback) ||
        Queue(rejection.realm, callback, 0) != 0)
      pyv8c_rejection_advance(&rejection.phase, RejectionSignal::PostFailed);
  }
}

void CallbackRegistry::NotifyRejection(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto* isolate = info.GetIsolate();
  auto* host = static_cast<V8Runtime*>(isolate->GetData(0));
  const auto id = info.Data().As<v8::BigInt>()->Uint64Value();
  const auto found = host->callbacks_->rejections_.find(id);
  if (found == host->callbacks_->rejections_.end()) return;
  auto& rejection = found->second;
  auto promise = rejection.promise.Get(isolate);
  if (promise.IsEmpty()) return;
  const auto action = pyv8c_rejection_advance(&rejection.phase, RejectionSignal::Notify);
  if (action != RejectionAction::DispatchUnhandled && action != RejectionAction::DispatchHandled) return;
  const bool handled = action == RejectionAction::DispatchHandled;
  try {
    const bool canceled = DispatchRejection(isolate->GetCurrentContext(), promise, handled);
    if (!handled && !canceled && !isolate->IsExecutionTerminating())
      std::cerr << "Unhandled Promise rejection: realm=" << rejection.realm << " candidate=" << id << '\n';
  } catch (...) {
    if (!isolate->IsExecutionTerminating())
      isolate->ThrowException(v8::Exception::Error(v8::String::NewFromUtf8Literal(isolate, "Rejection dispatch failed")));
  }
  pyv8c_rejection_advance(&rejection.phase, RejectionSignal::Finish);
  rejection.promise.SetWeak();
}
