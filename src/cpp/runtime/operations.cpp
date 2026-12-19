#include "runtime/v8_runtime.h"

std::int32_t V8Runtime::RunOneTask(std::uint64_t generation,
                                    std::uint64_t timeout_ns, TaskRun* out) {
  if (!IsOwner()) return static_cast<int>(RuntimeStatus::WrongThread);
  if (closed_) return static_cast<int>(RuntimeStatus::Closed);
  if (entered_ != 0 || !out) return static_cast<int>(RuntimeStatus::InvalidArgument);
  std::uint32_t result = 0;
  const auto status = pyv8c_runtime_run_one_with_executor(
      runtime_, generation, timeout_ns, ExecuteTask, this, &result);
  Run([&](auto&) { registry_->Collect(); return true; });
  if (!status) *out = static_cast<TaskRun>(result);
  return status;
}

std::int32_t V8Runtime::WakeGeneration(std::uint64_t* out) {
  if (!IsOwner()) return static_cast<int>(RuntimeStatus::WrongThread);
  if (closed_ || !out) return static_cast<int>(RuntimeStatus::InvalidArgument);
  return pyv8c_runtime_wake_generation(runtime_, out);
}

std::int32_t V8Runtime::ResourceState(ResourceStats* out) {
  if (!IsOwner()) return static_cast<int>(RuntimeStatus::WrongThread);
  if (!out) return static_cast<int>(RuntimeStatus::InvalidArgument);
  if (closed_) { *out = final_resource_state_; return 0; }
  return Forward(pyv8c_resource_stats, out);
}
