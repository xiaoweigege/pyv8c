#pragma once
#include "operation_abi.h"

inline constexpr std::uint32_t kSchedulerAbiVersion = 4;
static_assert(kSchedulerAbiVersion == 4);
enum class TimerOp : std::uint32_t { Attach, Detach, Now, Origin, Timeout, Interval, Cancel, Wait, Pop, Claim, Finish };
struct TimerReply { std::uint64_t realm, wait; double time; std::uint32_t id, repeat; };
static_assert(sizeof(TimerReply) == 32 && alignof(TimerReply) == 8 &&
              offsetof(TimerReply, time) == 16 && offsetof(TimerReply, repeat) == 28);
extern "C" std::int32_t pyv8c_timer(Runtime*, TimerOp, std::uint64_t, std::uint32_t, TimerReply*);
struct OperationPort;
struct OperationWaiter;
struct DispatchHandles { OperationPort* port; OperationWaiter* waiter; };
enum class TaskRun : std::uint32_t { Idle = 0, Executed = 1, Deadline = 2, CloseRequested = 3 };
struct SchedulerStats { std::uint64_t posted, delivered, discarded, queued, waiters; };
static_assert(sizeof(DispatchHandles) == 16 && alignof(DispatchHandles) == 8);
static_assert(offsetof(DispatchHandles, port) == 0 && offsetof(DispatchHandles, waiter) == 8);
static_assert(sizeof(SchedulerStats) == 40 && alignof(SchedulerStats) == 8);
static_assert(offsetof(SchedulerStats, posted) == 0 && offsetof(SchedulerStats, delivered) == 8 &&
              offsetof(SchedulerStats, discarded) == 16 && offsetof(SchedulerStats, queued) == 24 &&
              offsetof(SchedulerStats, waiters) == 32);
static_assert(sizeof(TaskRun) == 4 && static_cast<std::uint32_t>(TaskRun::Idle) == 0 &&
              static_cast<std::uint32_t>(TaskRun::Executed) == 1 && static_cast<std::uint32_t>(TaskRun::Deadline) == 2 &&
              static_cast<std::uint32_t>(TaskRun::CloseRequested) == 3);

// Watch transfers exclusive result consumption to the waiter. Each endpoint
// independently survives Runtime destruction. Destroy only after its calls end.
// Posting is thread-safe and copies ordinary bytes, never JS/V8 values.
// Success means queued; owner processing still validates scope and deadline.
extern "C" {
std::uint32_t pyv8c_scheduler_abi_version();
std::int32_t pyv8c_operation_watch(Runtime*, OperationHandle, DispatchHandles*);
std::int32_t pyv8c_port_finish(const OperationPort*, std::int32_t error, const std::uint8_t*, std::size_t);
std::int32_t pyv8c_port_cancel(const OperationPort*);
std::int32_t pyv8c_port_clone(const OperationPort*, OperationPort**);
void pyv8c_port_destroy(OperationPort*);
// Relative waiting budget only; expiry returns Pending without cancellation.
// Owner may poll (timeout=0), but cannot block on a Pending waiter.
std::int32_t pyv8c_waiter_take(const OperationWaiter*, std::uint64_t timeout_ns, OperationReply*);
void pyv8c_waiter_destroy(OperationWaiter*);
// Owned ordinary-data token; release is called exactly once, even on error.
// Notification is outside Runtime/mailbox locks and does not consume the reply.
std::int32_t pyv8c_waiter_subscribe(const OperationWaiter*, void(*notify)(std::uintptr_t),
                                 void(*release)(std::uintptr_t), std::uintptr_t data);
// Owner only; one task, no callback or nested event-loop execution.
std::int32_t pyv8c_runtime_run_one(Runtime*, std::uint64_t timeout_ns, std::uint32_t*);
std::int32_t pyv8c_scheduler_stats(Runtime*, SchedulerStats*);
}
