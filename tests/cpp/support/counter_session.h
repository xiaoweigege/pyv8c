#pragma once
#include "probe_abi.h"

#include <memory>
#include <string>
#include <thread>
#include <unordered_map>

#include "v8.h"
#include "runtime_abi.h"
#include "runtime/v8_runtime.h"

// One owner thread. The session must be closed while its Isolate is entered,
// before destroying that Isolate. No V8 handles may be accessed from a worker.
class CounterSession final {
 public:
  explicit CounterSession(V8Runtime& host);
  ~CounterSession();
  CounterSession(const CounterSession&) = delete;
  CounterSession& operator=(const CounterSession&) = delete;

  bool Install(v8::Local<v8::Context> context);
  bool Evaluate(v8::Local<v8::Context> context, const char* source,
                const std::string& expected);
  bool Close();
  bool Stats(CounterStats* result) const;
  bool IsOwner() const;

 private:
  struct Wrapper {
    CounterSession* session;
    std::uint64_t id;
    v8::Global<v8::Object> object;
  };

  static void CreateCounter(const v8::FunctionCallbackInfo<v8::Value>& info);
  static void ReadCounter(const v8::FunctionCallbackInfo<v8::Value>& info);
  static void Collect(const v8::WeakCallbackInfo<Wrapper>& info);

  const std::thread::id owner_ = std::this_thread::get_id();
  V8Runtime* host_;
  v8::Isolate* isolate_;
  Runtime* runtime_;
  bool closed_ = false;
  bool release_failed_ = false;
  v8::Global<v8::Object> callback_data_;
  std::unordered_map<Wrapper*, std::unique_ptr<Wrapper>> wrappers_;
};
