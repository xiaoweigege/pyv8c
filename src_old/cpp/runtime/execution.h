#pragma once
#include <cstdint>
#include <string>
#include "operation_abi.h"

enum class ExecutionState { Completed, Exception, Terminated, Rejected };
struct ExecutionResult {
  ExecutionState state = ExecutionState::Rejected;
  std::int32_t status = 0;
  OperationHandle operation{};
  std::string value;
  std::string error;
};
