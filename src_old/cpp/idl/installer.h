#pragma once
#include <vector>
#include "idl/plan_view.h"
#include "v8.h"

namespace window_plan {
struct Policy;
struct NativeAdapter {
  using Bind = v8::Local<v8::Value> (*)(void*, BindingOp);
  v8::FunctionCallback (*dispatch)(AdapterKind);
  Bind bind;
  void* session;
  void (*properties)(const NativeAdapter&, Receiver, v8::Local<v8::ObjectTemplate>);
  const Policy* policy{};
  v8::Local<v8::Value> Data(BindingOp) const;
};

// Stack-scoped. Window bootstrap and lazy constructors need no native adapter.
class BindingInstaller {
 public:
  BindingInstaller(const BindingPlanView& view, v8::Isolate* vm, NativeAdapter adapter = {})
      : plan(view), isolate(vm), native(adapter) {}
  bool InstallInterfaces(v8::Local<v8::Context>, v8::Local<v8::FunctionTemplate> event_target,
                         std::vector<v8::Global<v8::FunctionTemplate>>& cache) const;
  void ConfigureConstructor(v8::Local<v8::FunctionTemplate>, const Interface&) const;
  void InstallTemplateMembers(const Interface&, v8::Local<v8::FunctionTemplate>) const;
  bool InstallPrototype(v8::Local<v8::Context>, const Interface&,
                        v8::Local<v8::FunctionTemplate>, v8::Local<v8::Function>) const;

 private:
  const BindingPlanView& plan;
  v8::Isolate* const isolate;
  const NativeAdapter native;
  static void ResolveConstructor(v8::Local<v8::Name>, const v8::PropertyCallbackInfo<v8::Value>&);
  v8::Local<v8::FunctionTemplate> MakeTemplate(std::size_t, v8::Local<v8::FunctionTemplate>) const;
  bool Materialize(v8::Local<v8::Context>, const Interface&, v8::Local<v8::FunctionTemplate>,
                   v8::Local<v8::Function> parent, v8::Local<v8::Function>& constructor) const;
  enum class Access { Method, Get, Set };
  v8::Local<v8::FunctionTemplate> MemberTemplate(
      v8::Local<v8::FunctionTemplate>, const Member&, v8::Local<v8::Name>, Access) const;
  bool InstallObject(v8::Local<v8::Context>, const Interface&, v8::Local<v8::Object>,
                     std::span<const Member>, v8::Local<v8::FunctionTemplate>,
                     v8::Local<v8::Function>) const;
};
}  // namespace window_plan
