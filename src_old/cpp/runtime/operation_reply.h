#pragma once
#include "operation_abi.h"

// Rust owns both byte buffers. Keep all borrowed views within this scope.
struct ScopedOperationReply final : OperationReply {
  ScopedOperationReply() : OperationReply{} {}
  ScopedOperationReply(const ScopedOperationReply&) = delete;
  ScopedOperationReply& operator=(const ScopedOperationReply&) = delete;
  ~ScopedOperationReply() {
    if (data || label) pyv8c_operation_reply_free(this);
  }
};
