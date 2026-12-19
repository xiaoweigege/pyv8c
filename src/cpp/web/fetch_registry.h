#pragma once
#include <cstdint>
#include <map>
#include <memory>
#include "binding_abi.h"
#include "v8.h"

class WebSession;
// Owner-only JS leases. Rust owns request lifecycle, policy and settlement.
class FetchRegistry final {
 public:
  explicit FetchRegistry(WebSession& session) : session_(session) {}
  void Invoke(BindingOp, const v8::FunctionCallbackInfo<v8::Value>&);
  void Cancel(std::uint64_t realm);
  void Close();

 private:
  struct FetchHandles {
    v8::Global<v8::Context> context;
    v8::Global<v8::Promise::Resolver> resolver;
    v8::Global<v8::Value> result;
    std::uint64_t realm = 0;
    std::uint64_t key = 0;
  };
  void Finish(std::uint64_t, v8::Local<v8::Value> reason = {});
  static void Deliver(const v8::FunctionCallbackInfo<v8::Value>&);
  WebSession& session_;
  std::map<std::uint64_t, std::shared_ptr<FetchHandles>> pending_;
};
