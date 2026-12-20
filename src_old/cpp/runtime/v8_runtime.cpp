#include "runtime/callback_registry.h"
#include "runtime/v8_runtime.h"
#include "idl/window_context.h"

#include "libplatform/libplatform.h"
#include <exception>
#include <iostream>
#include <limits>
#include <stdexcept>
#include <utility>

V8Runtime::V8Runtime(V8Platform::Lease platform, const window_plan::BindingPlanView& binding_plan,
                     Runtime* group_runtime)
    : binding_plan_(binding_plan), platform_(std::move(platform)), standalone_(!group_runtime),
      runtime_(group_runtime) {
  if (!platform_.Get())
    throw std::logic_error("cannot attach to closed V8 environment");
  try {
    allocator_.reset(v8::ArrayBuffer::Allocator::NewDefaultAllocator());
    if (!allocator_) throw std::bad_alloc();
    v8::Isolate::CreateParams params;
    params.array_buffer_allocator = allocator_.get();
    isolate_ = v8::Isolate::New(params);
    if (!isolate_) throw std::bad_alloc();
    // Favor a smaller heap across repeated Window replacements.
    isolate_->SetMemorySaverMode(true);
    isolate_->SetMicrotasksPolicy(v8::MicrotasksPolicy::kExplicit);
    isolate_->SetData(0, this);
    isolate_->SetPromiseRejectCallback(CallbackRegistry::PromiseRejected);
    window_plan::InstallAccessErrorHandler(isolate_);
    if (standalone_) runtime_ = pyv8c_runtime_create();
    if (!runtime_) throw std::bad_alloc();
    registry_ = std::make_unique<RealmRegistry>(isolate_, runtime_, binding_plan_);
    callbacks_ = std::make_unique<CallbackRegistry>(*this);
    executor_ = std::make_unique<ScriptExecutor>(runtime_, *registry_);
  } catch (...) {
    callbacks_.reset();
    registry_.reset();
    if (standalone_ && runtime_) pyv8c_runtime_destroy(runtime_);
    if (isolate_) {
      v8::platform::NotifyIsolateShutdown(platform_.Get(), isolate_);
      isolate_->Dispose();
    }
    allocator_.reset();
    throw;
  }
}

V8Runtime::~V8Runtime() {
  if (!closed_) {
    const bool success = Close();
    if (!closed_) std::terminate();  // Live leases/owner misuse cannot be recovered.
    if (!success) std::cerr << "V8Runtime cleanup failed: errors=" << final_resource_state_.cleanup_failures
                            << " last_error=" << final_resource_state_.last_error << '\n';
  }
}

bool V8Runtime::IsOwner() const {
  return owner_ == std::this_thread::get_id();
}

bool V8Runtime::IsEntered() const {
  return IsOwner() && !closed_ && entered_ != 0 &&
         v8::Isolate::TryGetCurrent() == isolate_;
}

bool V8Runtime::Run(const std::function<bool(V8Runtime&)>& operation) {
  if (!IsOwner() || closed_ || !operation) return false;
  struct Entry {
    std::size_t& depth;
    explicit Entry(std::size_t& value) : depth(value) { ++depth; }
    ~Entry() { --depth; }
  } entry(entered_);
  v8::Isolate::Scope isolate_scope(isolate_);
  v8::HandleScope handles(isolate_);
  // Run bounded V8 foreground maintenance only at an outer owner boundary.
  if (entered_ == 1) {
    for (int i = 0; i < 4 && v8::platform::PumpMessageLoop(platform_.Get(), isolate_); ++i) {}
  }
  const bool result = operation(*this);
  if (entered_ == 1) callbacks_->Collect();
  return result;
}

std::int32_t V8Runtime::EntryStatus() const {
  if (!IsOwner()) return static_cast<int>(RuntimeStatus::WrongThread);
  if (closed_) return static_cast<int>(RuntimeStatus::Closed);
  return IsEntered() ? 0 : static_cast<int>(RuntimeStatus::InvalidArgument);
}

std::int32_t V8Runtime::CreateBrowser(ObjectHandle* out) {
  return Forward(pyv8c_browser_create, out);
}
std::int32_t V8Runtime::CreateProfile(ObjectHandle browser, ObjectHandle* out) {
  return Forward(pyv8c_profile_create, browser, out);
}
std::int32_t V8Runtime::CreatePage(ObjectHandle profile, ObjectHandle* out) {
  return Forward(pyv8c_page_create, profile, out);
}
std::int32_t V8Runtime::CurrentDocument(ObjectHandle page, DocumentToken* out) {
  return Forward(pyv8c_page_document, page, out);
}
std::int32_t V8Runtime::ReplaceDocument(DocumentToken expected, DocumentToken* out) {
  const auto entry = EntryStatus();
  if (entry) return entry;
  const auto status = pyv8c_page_replace_document(runtime_, expected, out);
  if (status) return status;
  return registry_->Prune() ? 0 : static_cast<int>(RuntimeStatus::Panic);
}
std::int32_t V8Runtime::CloseObject(ObjectHandle object) {
  const auto entry = EntryStatus();
  if (entry) return entry;
  const auto status = pyv8c_object_close(runtime_, object);
  if (status) return status;
  return registry_->Prune() ? 0 : static_cast<int>(RuntimeStatus::Panic);
}
std::int32_t V8Runtime::LifecycleState(LifecycleStats* out) {
  return Forward(pyv8c_lifecycle_stats, out);
}

bool V8Runtime::BindRealmCleanup(std::uint64_t id, const void* owner, RealmCleanup cleanup) {
  return IsEntered() && registry_->BindCleanup(id, owner, std::move(cleanup));
}

bool V8Runtime::DetachRealm(std::uint64_t id, RealmExit reason) {
  return IsEntered() && registry_->Detach(id, reason);
}

std::uint64_t V8Runtime::CreateRealm(DocumentToken document, const AgentOrigin& origin) {
  return IsEntered() ? registry_->Bind(document, origin) : 0;
}

std::int32_t V8Runtime::ReplaceWindow(std::uint64_t realm, DocumentToken* next,
                                       std::uint64_t* next_realm, std::uint64_t parent,
                                       const AgentOrigin* origin) {
  if (!IsEntered() || !next || !next_realm || (executor_->Active() && !parent) ||
      (parent && (GetRealm(parent).IsEmpty() || GetRealm(parent) != isolate_->GetCurrentContext())))
    return static_cast<int>(RuntimeStatus::InvalidArgument);
  auto context = GetRealm(realm);
  if (context.IsEmpty()) return static_cast<int>(RuntimeStatus::Closed);
  // V8 requires the original global template when reattaching a WindowProxy.
  auto templates = registry_->Templates(realm);
  auto proxy = context->Global();
  const auto status = ReplaceDocument(registry_->Document(realm), next);
  if (status) return status;
  context->DetachGlobal();
  isolate_->ContextDisposedNotification(parent ? v8::ContextDependants::kSomeDependants
                                                : v8::ContextDependants::kNoDependants);
  *next_realm = registry_->Bind(*next, origin ? *origin : AgentOrigin{}, templates, proxy);
  return *next_realm ? 0 : static_cast<int>(RuntimeStatus::Panic);
}

HostInspector* V8Runtime::EnableInspector() {
  return IsEntered() ? registry_->EnableInspector() : nullptr;
}

std::uint64_t V8Runtime::RealmIdForContext(v8::Local<v8::Context> context) const {
  return IsEntered() ? registry_->Id(context) : 0;
}

std::uint64_t V8Runtime::AgentForContext(v8::Local<v8::Context> context) const {
  return IsEntered() ? registry_->AgentForContext(context) : 0;
}

bool V8Runtime::CanRunCallback(v8::Local<v8::Context> context) const {
  return IsEntered() && executor_->CanRunCallback(context);
}

v8::Local<v8::Context> V8Runtime::GetRealm(std::uint64_t id) const {
  return IsEntered() ? registry_->Get(id) : v8::Local<v8::Context>();
}

v8::Local<v8::FunctionTemplate> V8Runtime::EventTargetTemplate(std::uint64_t id) {
  return IsEntered() ? registry_->Templates(id).event_target : v8::Local<v8::FunctionTemplate>();
}

std::uint64_t V8Runtime::FindRealm(v8::Local<v8::Context> context) const {
  return IsEntered() ? registry_->Find(context) : 0;
}

bool V8Runtime::ReleaseRealm(std::uint64_t id) {
  return IsEntered() && !active_sessions_ && registry_->Release(id);
}

std::size_t V8Runtime::RealmCount() const {
  return IsOwner() && registry_ ? registry_->Size() : 0;
}
std::size_t V8Runtime::RetiredRealmCount() const {
  return IsOwner() && registry_ ? registry_->RetiredSize() : 0;
}
std::size_t V8Runtime::AgentQueueCount() const {
  return IsOwner() && registry_ ? registry_->AgentQueueSize() : 0;
}

Runtime* V8Runtime::AttachSession() {
  if (!IsEntered()) return nullptr;
  ++active_sessions_;
  return runtime_;
}

void V8Runtime::DetachSession() {
  if (!IsOwner() || active_sessions_ == 0) std::terminate();
  --active_sessions_;
}

std::uint64_t V8Runtime::AllocateObserverId() {
  if (!IsEntered() || next_observer_id_ == std::numeric_limits<std::uint64_t>::max()) return 0;
  return ++next_observer_id_;
}

bool V8Runtime::Close() {
  if (!IsOwner() || active_sessions_ != 0 || entered_ != 0) return false;
  if (closed_) return !close_failed_;
  {
    v8::Isolate::Scope isolate_scope(isolate_);
    v8::HandleScope handles(isolate_);
    callbacks_.reset();
    executor_.reset();
    close_failed_ = !registry_->Clear();
    registry_.reset();
    const auto close_status = pyv8c_runtime_close(runtime_);
    const auto stats_status = pyv8c_resource_stats(runtime_, &final_resource_state_);
    const auto destroy_status = standalone_ ? pyv8c_runtime_destroy(runtime_) : 0;
    close_failed_ = close_failed_ || close_status != 0 || stats_status != 0 || destroy_status != 0;
    runtime_ = nullptr;
  }
  v8::platform::NotifyIsolateShutdown(platform_.Get(), isolate_);
  isolate_->Dispose();
  isolate_ = nullptr;
  allocator_.reset();
  closed_ = true;
  platform_.Reset();
  return !close_failed_;
}
