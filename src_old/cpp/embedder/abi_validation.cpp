#include "embedder/abi_validation.h"
#include "execution_abi.h"
#include "host_action_abi.h"
#include "agent_abi.h"
#include "resource_abi.h"
#include "scheduler_abi.h"
#include "dom_abi.h"

void ValidateRuntimeAbi() {
  if (pyv8c_host_action_abi_version() != kHostActionAbiVersion)
    throw InitializationError(5, "Rust host action ABI version mismatch");
  if (pyv8c_agent_abi_version() != kAgentAbiVersion) throw InitializationError(5, "Rust agent ABI version mismatch");
  if (pyv8c_runtime_abi_version() != kRuntimeAbiVersion)
    throw InitializationError(5, "Rust runtime ABI version mismatch");
  if (pyv8c_scheduler_abi_version() != kSchedulerAbiVersion)
    throw InitializationError(5, "Rust scheduler ABI version mismatch");
  if (pyv8c_resource_abi_version() != kResourceAbiVersion)
    throw InitializationError(5, "Rust resource ABI version mismatch");
  if (pyv8c_execution_abi_version() != kExecutionAbiVersion)
    throw InitializationError(5, "Rust execution ABI version mismatch");
  DomAbiInfo abi{};
  if (pyv8c_dom_abi_version() != kDomAbiVersion ||
      pyv8c_dom_abi_info(&abi) != 0 || abi.version != kDomAbiVersion ||
      abi.request_size != sizeof(DomRequest) || abi.reply_size != sizeof(DomReply) ||
      abi.text_size != sizeof(DomText))
    throw InitializationError(9, "DOM ABI layout/version mismatch");
}
