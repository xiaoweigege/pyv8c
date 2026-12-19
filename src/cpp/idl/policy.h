#pragma once
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include "host_abi.h"
#include "v8.h"

namespace window_plan {
using Call = v8::FunctionCallbackInfo<v8::Value>;
struct BindingPlanView;
struct Policy {
  explicit Policy(const BindingPlanView& plan) : binding_plan(plan) {}
  const BindingPlanView& binding_plan;
  struct Entry {
    HostExtension callback;
    void* data;
    std::string json;
    std::string frame_json{};
  };
  std::map<int, Entry> entries;
  void* diagnostics = nullptr; // borrowed from Rust until owner shutdown
  void Attach(v8::Local<v8::Context>, v8::Isolate*, bool child = false);
};
void Unsupported(const Call&);
void MemberCall(const Call&);
void PromiseCall(const Call&);
}
