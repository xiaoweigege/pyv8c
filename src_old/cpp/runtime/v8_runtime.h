#pragma once

#include <cstddef>
#include <functional>
#include <memory>
#include <thread>

#include "embedder/v8_platform.h"
#include "runtime_abi.h"
#include "lifecycle_abi.h"
#include "operation_abi.h"
#include "scheduler_abi.h"
#include "resource_abi.h"
#include "runtime/script_executor.h"
#include "execution_abi.h"
#include "agent_abi.h"
#include "v8.h"
#include "runtime/inspector.h"
#include "runtime/realm_registry.h"
#include "idl/plan_view.h"

class CallbackRegistry;

// One owner thread and one Isolate/Runtime. Entered callbacks may use Local
// handles, which must not escape Run. Session leases block Host/Realm teardown.
class V8Runtime final {
 public:
  V8Runtime(V8Platform::Lease platform, const window_plan::BindingPlanView& binding_plan,
            Runtime* group_runtime = nullptr);
  const window_plan::BindingPlanView& binding_plan() const { return binding_plan_; }
  ~V8Runtime();
  V8Runtime(const V8Runtime&) = delete;
  V8Runtime& operator=(const V8Runtime&) = delete;

  bool Run(const std::function<bool(V8Runtime&)>& operation);
  // Entered owner only. deadline uses the existing Runtime monotonic domain.
  ExecutionResult Evaluate(v8::Local<v8::Context>, const char* source, std::uint64_t deadline_ns = 0);
  ExecutionResult Evaluate(std::uint64_t realm, const char* source, std::uint64_t deadline_ns = 0);
  std::int32_t CreateExecutionControl(ExecutionControl**);
  std::int32_t PrepareEvaluation(std::uint64_t realm, std::uint64_t deadline_ns, EvaluationHandles*);
  std::int32_t PrepareCallback(std::uint64_t realm, std::uint64_t deadline_ns, EvaluationHandles*);
  // Owner-only internal continuation. Uses the same operation/queue/budget as
  // prepared evaluations; callback and V8 handles never enter the Rust inbox.
  std::int32_t QueueCallback(std::uint64_t realm, v8::Local<v8::Function>, std::uint64_t deadline = 0);
  // Callback inside an existing script/checkpoint; no nested checkpoint.
  v8::MaybeLocal<v8::Value> Call(v8::Local<v8::Context>, v8::Local<v8::Function>,
                               v8::Local<v8::Value> receiver, int argc, v8::Local<v8::Value>* argv);
  bool EnqueueMicrotask(v8::Local<v8::Function>);
  HostInspector* EnableInspector();
  std::int32_t CreateBrowser(ObjectHandle*);
  std::int32_t CreateProfile(ObjectHandle browser, ObjectHandle*);
  std::int32_t CreatePage(ObjectHandle profile, ObjectHandle*);
  std::int32_t CurrentDocument(ObjectHandle page, DocumentToken*);
  std::int32_t ReplaceDocument(DocumentToken expected, DocumentToken*);
  std::int32_t ReplaceWindow(std::uint64_t realm, DocumentToken*, std::uint64_t* next_realm,
                             std::uint64_t parent = 0, const AgentOrigin* origin = nullptr);
  std::int32_t CloseObject(ObjectHandle);
  std::int32_t LifecycleState(LifecycleStats*);
  std::int32_t OperationTime(std::uint64_t* out) { return Forward(pyv8c_operation_now_ns, out); }
  std::int32_t SubmitOperation(const OperationOptions& options, OperationHandle* out) { return Forward(pyv8c_operation_submit, &options, out); }
  std::int32_t FinishOperation(OperationHandle operation, std::int32_t error,
                                      const std::uint8_t* data, std::size_t length) { return Forward(pyv8c_operation_finish, operation, error, data, length); }
  std::int32_t CancelOperation(OperationHandle operation) { return Forward(pyv8c_operation_cancel, operation); }
  std::int32_t InspectOperation(OperationHandle operation, OperationInfo* out) { return Forward(pyv8c_operation_info, operation, out); }
  std::int32_t TakeOperation(OperationHandle operation, OperationReply* out) { return Forward(pyv8c_operation_take, operation, out); }
  std::int32_t SweepOperations(std::uint64_t* out) { return Forward(pyv8c_operations_sweep, out); }
  std::int32_t OperationsState(OperationStats* out) { return Forward(pyv8c_operation_stats, out); }
  std::int32_t WatchOperation(OperationHandle operation, DispatchHandles* out) { return Forward(pyv8c_operation_watch, operation, out); }
  std::int32_t SchedulerState(SchedulerStats* out) { return Forward(pyv8c_scheduler_stats, out); }
  // Outside Run only. One data or prepared JS task, selected by the Rust queue.
  static std::int32_t ExecuteTask(void*, const EvaluationView*);
  void CollectRealms() { registry_->Collect(); }
  std::int32_t RunOneTask(std::uint64_t generation, std::uint64_t timeout_ns, TaskRun*);
  std::int32_t RunOneTask(std::uint64_t timeout_ns, TaskRun* out) {
    std::uint64_t generation = 0;
    const auto status = WakeGeneration(&generation);
    return status ? status : RunOneTask(generation, timeout_ns, out);
  }
  std::int32_t WakeGeneration(std::uint64_t*);
  // After Close, returns the final owner-side diagnostic snapshot.
  std::int32_t ResourceState(ResourceStats*);
  std::uint64_t CreateRealm(DocumentToken document, const AgentOrigin& origin = {});
  std::uint64_t AgentForContext(v8::Local<v8::Context>) const;
  std::uint64_t RealmIdForContext(v8::Local<v8::Context>) const;
  Runtime* runtime() const { return runtime_; }
  bool CanRunCallback(v8::Local<v8::Context>) const;
  ObjectHandle RealmPage(std::uint64_t id) const { return registry_->Document(id).page; }
  v8::Local<v8::Context> GetRealm(std::uint64_t id) const;
  v8::Local<v8::FunctionTemplate> EventTargetTemplate(std::uint64_t id);
  std::uint64_t FindRealm(v8::Local<v8::Context> context) const;
  using RealmExit = RealmRegistry::Exit;
  using RealmCleanup = RealmRegistry::Cleanup;
  bool BindRealmCleanup(std::uint64_t id, const void* owner, RealmCleanup);
  v8::Local<v8::Context> OwnedContext(std::uint64_t id, const void* owner) const {
    return IsEntered() ? registry_->Owned(id, owner) : v8::Local<v8::Context>();
  }
  bool ClearOwner(const void* owner) { return IsEntered() && registry_->ClearOwner(owner); }
  bool DetachRealm(std::uint64_t id, RealmExit reason = RealmExit::Detach);
  bool ReleaseRealm(std::uint64_t id);
  std::size_t RealmCount() const;
  std::size_t RetiredRealmCount() const;
  std::size_t AgentQueueCount() const;

  Runtime* AttachSession();
  void DetachSession();
  std::uint64_t AllocateObserverId();
  bool Close();
  bool IsOwner() const;
  bool IsEntered() const;
  v8::Isolate* isolate() const { return IsEntered() ? isolate_ : nullptr; }

 private:
  ExecutionResult RunOperation(v8::Local<v8::Context>, std::uint64_t realm, ScriptExecutor::Input,
                               OperationHandle, std::uint64_t deadline, bool consume,
                               const ExecutionControl* control = nullptr);

  friend class CallbackRegistry;
  template<class Function, class... Args>
  std::int32_t Forward(Function fn, Args... args) const {
    const auto status = EntryStatus();
    return status ? status : fn(runtime_, args...);
  }
  std::int32_t EntryStatus() const;
  const std::thread::id owner_ = std::this_thread::get_id();
  const window_plan::BindingPlanView binding_plan_;
  V8Platform::Lease platform_;
  std::unique_ptr<v8::ArrayBuffer::Allocator> allocator_;
  v8::Isolate* isolate_ = nullptr;
  const bool standalone_;
  Runtime* runtime_ = nullptr;
  std::unique_ptr<RealmRegistry> registry_;
  std::unique_ptr<ScriptExecutor> executor_;
  std::unique_ptr<CallbackRegistry> callbacks_;
  std::size_t entered_ = 0;
  std::size_t active_sessions_ = 0;
  std::uint64_t next_observer_id_ = 0;
  bool closed_ = false;
  bool close_failed_ = false;
  ResourceStats final_resource_state_{};
};
