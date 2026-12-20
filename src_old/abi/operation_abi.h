#pragma once
#include "lifecycle_abi.h"

struct OperationHandle { std::uint64_t runtime, id; };
enum class OperationKind : std::uint32_t { Embedder = 1, Resource = 2 };
enum class OperationState : std::uint32_t { Pending = 0, Completed = 1, Failed = 2, Cancelled = 3 };
enum class CancelReason : std::uint32_t {
  None = 0, Explicit = 1, OwnerClosed = 2, DocumentReplaced = 3, Deadline = 4, RuntimeClosed = 5
};
inline constexpr std::uint32_t kOperationDocumentBound = 1;
struct OperationOptions {
  ObjectHandle target;
  DocumentToken document;
  // Absolute monotonic nanoseconds since this Runtime's creation; zero = none.
  std::uint64_t deadline_ns;
  const std::uint8_t* label;
  std::size_t label_len;
  std::uint32_t kind, flags;
};
struct OperationInfo {
  OperationHandle operation;
  ObjectHandle target;
  DocumentToken document;
  std::uint64_t deadline_ns;
  std::uint32_t kind, state, reason;
  std::int32_t error;
};
struct OperationReply {
  OperationInfo info;
  std::uint8_t* data;
  std::size_t data_len;
  std::uint8_t* label;
  std::size_t label_len;
};
struct OperationStats { std::uint64_t submitted, pending, terminal, consumed; };

static_assert(sizeof(OperationHandle) == 16 && alignof(OperationHandle) == 8);
static_assert(sizeof(OperationOptions) == 88 && alignof(OperationOptions) == 8);
static_assert(sizeof(OperationInfo) == 96 && alignof(OperationInfo) == 8);
static_assert(sizeof(OperationReply) == 128 && alignof(OperationReply) == 8);
static_assert(sizeof(OperationStats) == 32 && alignof(OperationStats) == 8);
#define PYV8C_OPERATION_OFFSET(type, field, offset) static_assert(offsetof(type, field) == offset)
PYV8C_OPERATION_OFFSET(OperationHandle, runtime, 0);
PYV8C_OPERATION_OFFSET(OperationHandle, id, 8);
PYV8C_OPERATION_OFFSET(OperationOptions, target, 0);
PYV8C_OPERATION_OFFSET(OperationOptions, document, 16);
PYV8C_OPERATION_OFFSET(OperationOptions, deadline_ns, 56);
PYV8C_OPERATION_OFFSET(OperationOptions, label, 64);
PYV8C_OPERATION_OFFSET(OperationOptions, label_len, 72);
PYV8C_OPERATION_OFFSET(OperationOptions, kind, 80);
PYV8C_OPERATION_OFFSET(OperationOptions, flags, 84);
PYV8C_OPERATION_OFFSET(OperationInfo, operation, 0);
PYV8C_OPERATION_OFFSET(OperationInfo, target, 16);
PYV8C_OPERATION_OFFSET(OperationInfo, document, 32);
PYV8C_OPERATION_OFFSET(OperationInfo, deadline_ns, 72);
PYV8C_OPERATION_OFFSET(OperationInfo, kind, 80);
PYV8C_OPERATION_OFFSET(OperationInfo, state, 84);
PYV8C_OPERATION_OFFSET(OperationInfo, reason, 88);
PYV8C_OPERATION_OFFSET(OperationInfo, error, 92);
PYV8C_OPERATION_OFFSET(OperationReply, info, 0);
PYV8C_OPERATION_OFFSET(OperationReply, data, 96);
PYV8C_OPERATION_OFFSET(OperationReply, data_len, 104);
PYV8C_OPERATION_OFFSET(OperationReply, label, 112);
PYV8C_OPERATION_OFFSET(OperationReply, label_len, 120);
PYV8C_OPERATION_OFFSET(OperationStats, submitted, 0);
PYV8C_OPERATION_OFFSET(OperationStats, pending, 8);
PYV8C_OPERATION_OFFSET(OperationStats, terminal, 16);
PYV8C_OPERATION_OFFSET(OperationStats, consumed, 24);
#undef PYV8C_OPERATION_OFFSET
static_assert(sizeof(OperationKind) == 4 && sizeof(OperationState) == 4 && sizeof(CancelReason) == 4);
static_assert(static_cast<std::uint32_t>(OperationKind::Embedder) == 1);
static_assert(static_cast<std::uint32_t>(OperationKind::Resource) == 2);
static_assert(static_cast<std::uint32_t>(OperationState::Pending) == 0);
static_assert(static_cast<std::uint32_t>(OperationState::Completed) == 1);
static_assert(static_cast<std::uint32_t>(OperationState::Failed) == 2);
static_assert(static_cast<std::uint32_t>(OperationState::Cancelled) == 3);
static_assert(static_cast<std::uint32_t>(CancelReason::None) == 0);
static_assert(static_cast<std::uint32_t>(CancelReason::Explicit) == 1);
static_assert(static_cast<std::uint32_t>(CancelReason::OwnerClosed) == 2);
static_assert(static_cast<std::uint32_t>(CancelReason::DocumentReplaced) == 3);
static_assert(static_cast<std::uint32_t>(CancelReason::Deadline) == 4);
static_assert(static_cast<std::uint32_t>(CancelReason::RuntimeClosed) == 5);

// Owner calls only. Cross-thread delivery and exclusive waiter consumption use
// scheduler_abi.h. Do not Take a watched operation through this raw interface.
// Take consumes terminal records even when suppressing stale payloads; Pending
// does not consume. Buffers belong to this DLL and must use reply_free.
extern "C" {
std::int32_t pyv8c_operation_now_ns(Runtime*, std::uint64_t*);
std::int32_t pyv8c_operation_submit(Runtime*, const OperationOptions*, OperationHandle*);
std::int32_t pyv8c_operation_finish(Runtime*, OperationHandle, std::int32_t error, const std::uint8_t*, std::size_t);
std::int32_t pyv8c_operation_cancel(Runtime*, OperationHandle);
std::int32_t pyv8c_operation_info(Runtime*, OperationHandle, OperationInfo*);
std::int32_t pyv8c_operation_take(Runtime*, OperationHandle, OperationReply*);
std::int32_t pyv8c_operations_sweep(Runtime*, std::uint64_t*);
std::int32_t pyv8c_operation_stats(Runtime*, OperationStats*);
void pyv8c_operation_reply_free(OperationReply*);
}
