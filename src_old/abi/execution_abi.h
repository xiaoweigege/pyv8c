#pragma once
#include "scheduler_abi.h"
inline constexpr std::uint32_t kExecutionAbiVersion = 8;
static_assert(kExecutionAbiVersion == 8);
struct EvaluationPort;
struct ExecutionControl;
enum class ExecutionControlReason : std::uint32_t { None = 0, Cancelled = 1, CloseRequested = 2 };
struct EvaluationHandles { OperationHandle operation; EvaluationPort* command; OperationWaiter* waiter; };
struct EvaluationView {
  OperationHandle operation;
  std::uint64_t realm, deadline_ns;
  const std::uint8_t* source;
  std::size_t source_len;
  const ExecutionControl* control;
  std::uint32_t kind, reserved;
};
enum class ExecutionTaskKind : std::uint32_t { Script = 0, Callback = 1 };
using EvaluationExecutor = std::int32_t (*)(void*, const EvaluationView*);
static_assert(sizeof(EvaluationHandles) == 32 && alignof(EvaluationHandles) == 8);
static_assert(offsetof(EvaluationHandles, command) == 16 && offsetof(EvaluationHandles, waiter) == 24);
static_assert(sizeof(EvaluationView) == 64 && alignof(EvaluationView) == 8);
static_assert(offsetof(EvaluationView, realm) == 16 && offsetof(EvaluationView, deadline_ns) == 24 &&
              offsetof(EvaluationView, source) == 32 && offsetof(EvaluationView, source_len) == 40 && offsetof(EvaluationView, control) == 48 &&
              offsetof(EvaluationView, kind) == 56 && offsetof(EvaluationView, reserved) == 60);
// Prepare on owner for a current document/Realm. Deadline is absolute and fixed.
// A command accepts one UTF-8 script; workers may post/cancel using ordinary data.
// Each handle may outlive Host; destruction must not overlap calls on that handle.
extern "C" {
std::uint32_t pyv8c_execution_abi_version();
// Watchdog epoch only. Zero reads, UINT64_MAX waits without a deadline.
std::uint64_t pyv8c_interrupt_wait(std::uint64_t epoch, std::uint64_t ns);
void pyv8c_interrupt_wake();
// Owned Host-level control survives Host destruction; request_close is
// thread-safe and only requests owner-side shutdown, never releases V8 itself.
std::int32_t pyv8c_execution_control_create(Runtime*, ExecutionControl**);
enum class EngineAction : std::uint32_t { Collect=0, Cancel=1, DeliverResource=2, Timer=3, Document=4 };
// Task view control is borrowed only until its executor returns.
std::uint32_t pyv8c_execution_control_reason(const ExecutionControl*);
std::int32_t pyv8c_execution_request_close(const ExecutionControl*);
// Increment the Runtime scheduler generation and wake its owner from any thread.
std::int32_t pyv8c_execution_wake(const ExecutionControl*);
// Owner-side generation snapshot, paired with run_one_with_executor below.
std::int32_t pyv8c_runtime_wake_generation(Runtime*, std::uint64_t*);
void pyv8c_execution_control_destroy(ExecutionControl*);
std::int32_t pyv8c_execution_acknowledge_close(Runtime*);
std::int32_t pyv8c_evaluation_prepare(Runtime*, const OperationOptions*, std::uint64_t realm, EvaluationHandles*);
std::int32_t pyv8c_callback_prepare(Runtime*, const OperationOptions*, std::uint64_t realm, EvaluationHandles*);
std::int32_t pyv8c_evaluation_post(const EvaluationPort*, const std::uint8_t*, std::size_t);
std::int32_t pyv8c_callback_post(const EvaluationPort*);
std::int32_t pyv8c_evaluation_cancel(const EvaluationPort*);
void pyv8c_evaluation_destroy(EvaluationPort*);
// Owner callback borrows source for the call, outside locks, and settles the same
// operation. Nested task pumping is rejected. Context is borrowed for this call.
std::int32_t pyv8c_runtime_run_one_with_executor(Runtime*, std::uint64_t generation,
    std::uint64_t timeout_ns, EvaluationExecutor, void*, std::uint32_t*);
}
