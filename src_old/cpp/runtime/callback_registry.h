#pragma once
#include "runtime/completion_queue.h"
#include "v8.h"
#include <map>

class V8Runtime;

// Only the owner accesses V8 handles. Rust subscriptions retain queue state alone.
class CallbackRegistry final {
 public:
  explicit CallbackRegistry(V8Runtime& host) : host_(host) {}
  ~CallbackRegistry() { completions_.Close(); }
  static void PromiseRejected(v8::PromiseRejectMessage);
  std::int32_t Queue(std::uint64_t realm, v8::Local<v8::Function>, std::uint64_t deadline);
  v8::Local<v8::Function> Find(std::uint64_t id) const;
  void ScheduleRejections(std::uint64_t agent);
  void Collect();

 private:
  struct Task {
    std::unique_ptr<OperationWaiter, decltype(&pyv8c_waiter_destroy)> waiter{nullptr, pyv8c_waiter_destroy};
    v8::Global<v8::Function> function;
  };
  struct Rejection {
    v8::Global<v8::Promise> promise;
    std::uint64_t realm;
    std::uint32_t phase = 0;  // Opaque Rust rejection state.
  };
  static void NotifyRejection(const v8::FunctionCallbackInfo<v8::Value>&);

  V8Runtime& host_;
  CallbackQueue completions_;
  std::list<std::uint64_t> ready_;
  std::map<std::uint64_t, Task> tasks_;
  std::map<std::uint64_t, Rejection> rejections_;
  std::uint64_t next_rejection_ = 0;
};
