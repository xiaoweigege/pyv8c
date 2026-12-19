#pragma once
#include <functional>
#include <map>
#include <memory>
#include "agent_abi.h"
#include "dom_abi.h"
#include "idl/window_context.h"
#include "runtime/inspector.h"

class MicrotaskStorage;

// Owner-only. The host checks entry/session guards before mutations. Rust
// decides Agent membership; each live Agent roots one V8 microtask queue.
class RealmRegistry final {
 public:
  enum class Exit { Replace, Detach };
  using Cleanup = std::function<bool(Exit)>;
  RealmRegistry(v8::Isolate*, Runtime*, const window_plan::BindingPlanView&);
  ~RealmRegistry();
  RealmRegistry(const RealmRegistry&) = delete;
  RealmRegistry& operator=(const RealmRegistry&) = delete;

  std::uint64_t Bind(DocumentToken, const AgentOrigin&, window_plan::WindowTemplates = {},
                     v8::Local<v8::Object> proxy = {});
  bool BindCleanup(std::uint64_t, const void* owner, Cleanup);
  v8::Local<v8::Context> Owned(std::uint64_t, const void* owner) const;
  bool ClearOwner(const void* owner);
  bool Detach(std::uint64_t, Exit = Exit::Detach);
  bool Prune();
  bool Release(std::uint64_t);
  void Collect();
  bool Clear();
  HostInspector* EnableInspector();
  HostInspector* inspector() const { return inspector_.get(); }

  v8::Local<v8::Context> Get(std::uint64_t) const;
  std::uint64_t Find(v8::Local<v8::Context>) const;
  std::uint64_t Id(v8::Local<v8::Context>) const;
  std::uint64_t AgentForContext(v8::Local<v8::Context>) const;
  v8::MicrotaskQueue* Queue(std::uint64_t agent) const;
  window_plan::WindowTemplates Templates(std::uint64_t) const;
  DocumentToken Document(std::uint64_t id) const { return active_.at(id).document; }
  std::uint64_t Agent(std::uint64_t id) const { return active_.at(id).agent; }
  std::size_t Size() const { return active_.size(); }
  std::size_t RetiredSize() const { return retired_.size(); }
  std::size_t AgentQueueSize() const { return agents_.size(); }

 private:
  struct Realm {
    v8::Global<v8::Context> context;
    DocumentToken document;
    std::uint64_t agent;
    v8::Global<v8::FunctionTemplate> event_target;
    v8::Global<v8::FunctionTemplate> window;
    Cleanup cleanup;
    const void* owner = nullptr;
  };
  bool Valid(std::uint64_t, const Realm&) const;
  void Retire(std::uint64_t);
  void ReleaseAgent(std::uint64_t);
  v8::Isolate* const isolate_;
  Runtime* const runtime_;
  const window_plan::BindingPlanView& binding_plan_;
  std::unique_ptr<HostInspector> inspector_;
  std::map<std::uint64_t, std::unique_ptr<MicrotaskStorage>> agents_;
  std::map<std::uint64_t, Realm> active_;
  // Retired Contexts can remain reachable from JS, never from host commands.
  std::map<std::uint64_t, Realm> retired_;
  std::uint64_t next_realm_id_ = 0;
  bool pruning_ = false;
  bool release_failed_ = false;
};
