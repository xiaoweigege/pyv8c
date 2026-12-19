#include "runtime/realm_registry.h"
#include "runtime/microtask_storage.h"
#include <limits>
#include <utility>
#include <vector>

RealmRegistry::RealmRegistry(v8::Isolate* isolate, Runtime* runtime,
                             const window_plan::BindingPlanView& plan)
    : isolate_(isolate), runtime_(runtime), binding_plan_(plan) {}
RealmRegistry::~RealmRegistry() = default;

v8::MicrotaskQueue* RealmRegistry::Queue(std::uint64_t agent) const {
  return agents_.at(agent)->queue.Get();
}

bool RealmRegistry::Clear() {
  inspector_.reset();
  active_.clear();
  retired_.clear();
  agents_.clear();
  return !release_failed_;
}

bool RealmRegistry::Valid(std::uint64_t id, const Realm& realm) const {
  ObjectInfo info{};
  return pyv8c_document_validate(runtime_, realm.document) == 0 &&
      pyv8c_object_info(runtime_, realm.document.document, &info) == 0 && info.realm == id;
}

bool RealmRegistry::BindCleanup(std::uint64_t id, const void* owner, Cleanup cleanup) {
  if (!owner || !cleanup) return false;
  auto found = active_.find(id);
  if (found == active_.end() || found->second.owner) return false;
  found->second.owner = owner;
  found->second.cleanup = std::move(cleanup);
  return true;
}

// Cleanup and retained DOM wrappers may need a context after its document
// token expires. Never use this accessor for script admission.
v8::Local<v8::Context> RealmRegistry::Owned(std::uint64_t id, const void* owner) const {
  if (!owner) return {};
  for (const auto* table : {&active_, &retired_}) {
    auto it = table->find(id);
    if (it != table->end() && it->second.owner == owner)
      return it->second.context.Get(isolate_);
  }
  return {};
}

bool RealmRegistry::ClearOwner(const void* owner) {
  // Detaching a root can prune other entries. Never keep iterators across it.
  std::vector<std::uint64_t> ids;
  for (const auto& [id, realm] : active_)
    if (realm.owner == owner) ids.push_back(id);
  bool ok = true;
  for (auto id : ids) if (!Detach(id)) ok = false;
  for (auto* table : {&active_, &retired_}) {
    for (auto& [id, realm] : *table) {
      if (realm.owner != owner) continue;
      realm.owner = nullptr;
      if (!realm.context.IsEmpty())
        window_plan::ClearRealmObjects(binding_plan_, isolate_, realm.context.Get(isolate_));
    }
  }
  return ok;
}

bool RealmRegistry::Detach(std::uint64_t id, Exit reason) {
  auto found = active_.find(id);
  if (found == active_.end()) return true;
  auto cleanup = std::exchange(found->second.cleanup, {});
  return !cleanup || cleanup(reason);
}

bool RealmRegistry::Prune() {
  // Closing a parent can recursively close child pages. The outer traversal
  // owns map erasure, including the newer IDs of all descendant Realms.
  if (pruning_) return true;
  struct Guard {
    bool& active;
    ~Guard() { active = false; }
  } guard{pruning_};
  pruning_ = true;
  bool success = true;
  for (auto it = active_.begin(); it != active_.end();) {
    if (Valid(it->first, it->second)) { ++it; continue; }
    const auto id = it++->first;
    if (!Detach(id)) success = false;
    Retire(id);
  }
  Collect();
  return success;
}

void RealmRegistry::Retire(std::uint64_t id) {
  auto node = active_.extract(id);
  auto& realm = node.mapped();
  if (inspector_) inspector_->ContextDestroyed(realm.context.Get(isolate_));
  realm.event_target.Reset();
  realm.window.Reset();
  realm.context.SetWeak();
  retired_.insert(std::move(node));
}

void RealmRegistry::ReleaseAgent(std::uint64_t id) {
  std::uint64_t last_agent = 0;
  if (pyv8c_agent_release(runtime_, id, &last_agent)) release_failed_ = true;
  else if (last_agent) agents_.erase(last_agent);
}

void RealmRegistry::Collect() {
  std::erase_if(retired_, [&](const auto& entry) {
    if (!entry.second.context.IsEmpty()) return false;
    ReleaseAgent(entry.first);
    return true;
  });
}

std::uint64_t RealmRegistry::Bind(DocumentToken document, const AgentOrigin& origin,
                                    window_plan::WindowTemplates templates,
                                    v8::Local<v8::Object> proxy) {
  if (next_realm_id_ == std::numeric_limits<std::uint64_t>::max()) return 0;
  if (pyv8c_document_validate(runtime_, document) != 0) return 0;
  ObjectInfo info{};
  if (pyv8c_object_info(runtime_, document.document, &info) != 0 || info.realm) return 0;
  const auto id = ++next_realm_id_;
  std::uint64_t agent = 0;
  if (pyv8c_agent_bind(runtime_, document, id, &origin, &agent) != 0) return 0;
  // Unwind registration even if queue/template allocation throws.
  struct Registration {
    RealmRegistry& registry;
    std::uint64_t id;
    ~Registration() { if (id) registry.ReleaseAgent(id); }
  } pending{*this, id};
  if (!agents_.contains(agent)) agents_.emplace(agent, std::make_unique<MicrotaskStorage>(isolate_));
  if (templates.window.IsEmpty()) templates = window_plan::MakeWindowTemplates(binding_plan_, isolate_);
  const auto context = window_plan::CreateWindowContext(binding_plan_, isolate_, Queue(agent), templates, proxy);
  if (context.IsEmpty()) return 0;
  context->SetEmbedderData(window_plan::ContextSlotIndex(window_plan::ContextSlot::RealmId),
                           v8::BigInt::NewFromUnsigned(isolate_, id));
  context->SetSecurityToken(v8::BigInt::NewFromUnsigned(isolate_, agent));
  active_.emplace(id, Realm{v8::Global<v8::Context>(isolate_, context), document, agent,
      v8::Global<v8::FunctionTemplate>(isolate_, templates.event_target),
      v8::Global<v8::FunctionTemplate>(isolate_, templates.window)});
  if (pyv8c_document_bind_realm(runtime_, document, id) != 0) {
    active_.erase(id);
    return 0;
  }
  pending.id = 0;
  if (inspector_) inspector_->ContextCreated(context);
  return id;
}

HostInspector* RealmRegistry::EnableInspector() {
  if (!inspector_) {
    inspector_ = std::make_unique<HostInspector>(isolate_);
    for (const auto& [id, realm] : active_) inspector_->ContextCreated(realm.context.Get(isolate_));
  }
  return inspector_.get();
}

std::uint64_t RealmRegistry::Id(v8::Local<v8::Context> context) const {
  constexpr auto slot = window_plan::ContextSlotIndex(window_plan::ContextSlot::RealmId);
  if (context.IsEmpty() || context->GetNumberOfEmbedderDataFields() <= slot) return 0;
  auto value = context->GetEmbedderData(slot);
  return value->IsBigInt() ? value.As<v8::BigInt>()->Uint64Value() : 0;
}

std::uint64_t RealmRegistry::AgentForContext(v8::Local<v8::Context> context) const {
  const auto id = Id(context);
  if (!id) return 0;
  if (auto it = active_.find(id); it != active_.end()) return it->second.agent;
  auto retired = retired_.find(id);
  return retired == retired_.end() ? 0 : retired->second.agent;
}

v8::Local<v8::Context> RealmRegistry::Get(std::uint64_t id) const {
  const auto found = active_.find(id);
  return found == active_.end() || !Valid(id, found->second) ?
      v8::Local<v8::Context>() : found->second.context.Get(isolate_);
}

window_plan::WindowTemplates RealmRegistry::Templates(std::uint64_t id) const {
  const auto& realm = active_.at(id);
  return {realm.event_target.Get(isolate_), realm.window.Get(isolate_)};
}

std::uint64_t RealmRegistry::Find(v8::Local<v8::Context> context) const {
  const auto id = Id(context);
  return id && Get(id) == context ? id : 0;
}

bool RealmRegistry::Release(std::uint64_t id) {
  const auto found = active_.find(id);
  if (found == active_.end()) return false;
  if (Valid(id, found->second) &&
      pyv8c_document_unbind_realm(runtime_, found->second.document, id) != 0) return false;
  Retire(id);
  Collect();
  return true;
}
