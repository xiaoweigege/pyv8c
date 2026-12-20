#pragma once
#include "runtime/execution.h"
#include "execution_abi.h"
#include "host_action_abi.h"
#include "v8.h"

#include <memory>
class Watchdog;
class RealmRegistry;

// All views and V8 locals are borrowed for this owner call only.
class ScriptExecutor final {
 public:
  struct Input {
    std::string_view source;
    v8::Local<v8::Function> callback{};
  };
  ScriptExecutor(Runtime*, RealmRegistry&);
  ~ScriptExecutor();
  ScriptExecutor(const ScriptExecutor&) = delete;
  ScriptExecutor& operator=(const ScriptExecutor&) = delete;

  bool Active() const { return agent_ != 0; }
  bool CanRunCallback(v8::Local<v8::Context>) const;
  // Host settles the ticket; only this outer entry owns a budget and checkpoint.
  ExecutionControlReason Run(v8::Local<v8::Context>, std::uint64_t realm, Input,
                             std::uint64_t deadline, const ExecutionControl*, ExecutionResult&);
  bool Enqueue(v8::Local<v8::Function>);
  v8::MaybeLocal<v8::Value> Call(v8::Local<v8::Context>, v8::Local<v8::Function>,
                                 v8::Local<v8::Value>, int argc, v8::Local<v8::Value>* argv);
  // Nested scripts inherit the caller's budget and exception boundary.
  static HostOutcome Classic(v8::Local<v8::Context>, const HostActionView&);
  static v8::MaybeLocal<v8::Value> CompileAndRun(v8::Local<v8::Context>, v8::Local<v8::String>,
                                                 v8::ScriptOrigin* = nullptr);
 private:
  Runtime* const runtime_;
  RealmRegistry& registry_;
  std::shared_ptr<Watchdog> watchdog_;
  ExecutionControl* control_ = nullptr;
  std::uint64_t agent_ = 0;
};
