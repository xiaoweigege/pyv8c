#include "support/web_session.h"
#include "test_support.h"
#include <iostream>

namespace pyv8c::tests {
namespace {
void Increment(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto* count = static_cast<int*>(info.Data().As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault));
  ++*count;
}
}
bool ExerciseAgents(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan());
  const bool success = host.Run([&](auto& owner) {
    const auto a = MakeTestPage(owner);
    const auto isolated = MakeTestPage(owner);
    ObjectHandle page{};
    DocumentToken document{};
    AgentOrigin inherited{}; inherited.kind = 2; inherited.inherit_realm = a.realm;
    if (owner.CreatePage(a.profile, &page) || owner.CurrentDocument(page, &document)) return false;
    const auto b = owner.CreateRealm(document, inherited);
    auto ca = owner.GetRealm(a.realm), cb = owner.GetRealm(b), ci = owner.GetRealm(isolated.realm);
    if (cb.IsEmpty() || owner.AgentForContext(ca) != owner.AgentForContext(cb) ||
        owner.AgentForContext(ca) == owner.AgentForContext(ci)) return false;
    WebSession dom(owner);
    if (!dom.Install(ca) || !dom.Install(cb) ||
        !WebSessionTestAccess::Evaluate(dom, ca, "globalThis.retained=document.body; retained.id='old'; globalThis.readOld=()=>retained.id; 'ok'", "ok")) return false;
    auto key = v8::String::NewFromUtf8Literal(owner.isolate(), "readOld");
    v8::Local<v8::Value> old_function;
    if (!ca->Global()->Get(ca, key).ToLocal(&old_function) ||
        !cb->Global()->Set(cb, key, old_function).FromMaybe(false)) return false;
    int shared_count = 0, isolated_count = 0;
    auto enqueue = [&](v8::Local<v8::Context> context, int& count) {
      v8::Context::Scope scope(context);
      owner.EnqueueMicrotask(v8::Function::New(context, Increment,
          v8::External::New(owner.isolate(), &count, v8::kExternalPointerTypeTagDefault)).ToLocalChecked());
    };
    enqueue(cb, shared_count); enqueue(ci, isolated_count);
    if (owner.Evaluate(ca, "'a'").status || shared_count != 1 || isolated_count != 0) return false;
    if (owner.Evaluate(ci, "'i'").status || isolated_count != 1) return false;
    // Replacing A cancels A's host operations, not B's queued microtasks.
    enqueue(cb, shared_count);
    if (owner.QueueCallback(a.realm, v8::Function::New(ca, Increment,
        v8::External::New(owner.isolate(), &shared_count, v8::kExternalPointerTypeTagDefault)).ToLocalChecked())) return false;
    DocumentToken next{};
    if (owner.ReplaceDocument(a.document, &next) || owner.Evaluate(cb, "'b'").status || shared_count != 2) return false;
    if (!WebSessionTestAccess::Evaluate(dom, cb, "readOld()", "old") || owner.FindRealm(ca) ||
        owner.Evaluate(ca, "'stale'").status != static_cast<int>(RuntimeStatus::StaleDocument)) return false;
    // The cancelled old-document continuation never starts user code.
    OperationStats operations{};
    if (owner.OperationsState(&operations) || operations.pending) return false;
    return owner.CloseObject(a.browser) == 0 && owner.CloseObject(isolated.browser) == 0;
  });
  if (!success) std::cerr << "Agent/queue isolation fixture failed\n";
  if (!host.Close() || !success) return false;

  V8Runtime gc_host(environment.Acquire(), TestBindingPlan());
  std::uint64_t retired = 0;
  bool staged = gc_host.Run([&](auto& owner) {
    const auto page = MakeTestPage(owner);
    DocumentToken document{};
    if (owner.CurrentDocument(page.page, &document) ||
        !(retired = page.realm) || owner.RealmCount() != 1 ||
        owner.AgentQueueCount() != 1 || owner.CloseObject(page.browser) ||
        owner.RealmCount() != 0 || owner.RetiredRealmCount() != 1 ||
        owner.AgentQueueCount() != 1) return false;
    return true;
  });
  if (!staged || !gc_host.Run([](auto& owner) {
        owner.isolate()->LowMemoryNotification();
        return true;
      })) return false;
  TaskRun run{};
  if (gc_host.RunOneTask(0, &run) || gc_host.RetiredRealmCount() != 0 ||
      gc_host.AgentQueueCount() != 0) return false;
  return gc_host.Close();
}
}
