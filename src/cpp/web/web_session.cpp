#include "web/web_session.h"
#include "web/bindings/conversions.h"
#include "idl/window_context.h"
#include <iostream>
#include <stdexcept>

using namespace webv8;

WebSession::WebSession(V8Runtime& host, window_plan::Policy* policy)
    : isolate_(host.isolate()), host_(&host), runtime_(host.AttachSession()), policy_(policy), resources_(host) {
  if (!runtime_) throw std::runtime_error("cannot attach to closed or foreign V8Runtime");
}
WebSession::~WebSession() {
  // Exception unwinding can leave Run before the owner destroys its session.
  if (!closed_) {
    if (host_->IsEntered()) Close();
    else host_->Run([&](auto&) { return Close(); });
    if (!closed_) std::terminate();  // Foreign thread or lost runtime lease.
    if (release_failed_) std::cerr << "Web session cleanup failed\n";
  }
  host_->DetachSession();
}

std::uint64_t WebSession::RealmId() {
  const auto id = host_->RealmIdForContext(isolate_->GetCurrentContext());
  if (id && host_->OwnedContext(id, this) == isolate_->GetCurrentContext()) return id;
  throw std::runtime_error("unknown native Realm");
}
std::vector<std::uint64_t> WebSession::Stats() {
  if(owner_!=std::this_thread::get_id()) return {};
  if(closed_) return closed_stats_;
  Reply r(this,{DomOperation::ReadDomStats}); if(r.status) return {}; return {r.value.ids,r.value.ids+r.value.ids_len};
}
bool WebSession::Close() {
  if(owner_!=std::this_thread::get_id()) return false;
  if(closed_) return !release_failed_;
  if(!host_->IsEntered()) return false;
  v8::HandleScope handles(isolate_);
  if (pyv8c_web_cleanup(runtime_, &adapter_, 0, false)) release_failed_ = true;
  closed_stats_=Stats();
  if (closed_stats_.size() != 3) release_failed_ = true;
  closed_=true;
  return !release_failed_;
}

std::int32_t WebSession::Effect(void* data, WebEffect op, std::uint64_t id) noexcept {
  auto& s = *static_cast<WebSession*>(data);
  using namespace window_plan;
  try {
    switch (op) {
      case WebEffect::Fetches: id ? s.fetches_.Cancel(id) : s.fetches_.Close(); break;
      case WebEffect::ReleaseObserver: s.observers_.Release(id); break;
      case WebEffect::Timers: id ? s.timers_.Detach(id) : s.timers_.Close(); break;
      case WebEffect::Events: id ? s.events_.Detach(id) : s.events_.Close(); break;
      case WebEffect::Resources: s.resources_.Close(); break;
      case WebEffect::InvalidateCallbacks:
        for (auto& [key, entry] : s.callback_data_)
          entry->object.Get(s.isolate_)->SetAlignedPointerInInternalField(0, nullptr, kWebSessionTag);
        s.callback_data_.clear();
        break;
      case WebEffect::Nodes: s.objects_.Close(); break;
      case WebEffect::ClearRealms:
        return s.host_->ClearOwner(&s) ? 0 : static_cast<int>(RuntimeStatus::Panic);
      case WebEffect::DetachForReplace:
        return s.host_->DetachRealm(id, V8Runtime::RealmExit::Replace) ? 0 : static_cast<int>(RuntimeStatus::Panic);
      case WebEffect::Detach:
        return s.host_->DetachRealm(id) ? 0 : static_cast<int>(RuntimeStatus::Panic);
      case WebEffect::ReleaseEvents: s.events_.ReleaseRetired(); break;
      case WebEffect::Templates: s.interface_templates_.clear(); break;
      case WebEffect::ClearChildren: {
        auto context = s.host_->OwnedContext(id, &s);
        if (context.IsEmpty()) return static_cast<int>(RuntimeStatus::StaleDocument);
        v8::Context::Scope scope(context);
        context->SetEmbedderData(ContextSlotIndex(ContextSlot::Children), v8::Array::New(s.isolate_));
        break;
      }
      case WebEffect::ClearSessionSlots: {
        auto context = s.host_->OwnedContext(id, &s);
        if (context.IsEmpty()) return static_cast<int>(RuntimeStatus::StaleDocument);
        for (auto slot : {ContextSlot::Policy, ContextSlot::Fixed, ContextSlot::WebSession})
          context->SetEmbedderData(ContextSlotIndex(slot), v8::Undefined(s.isolate_));
        break;
      }
      case WebEffect::PublishChildren: s.PublishChildren(id); break;
      case WebEffect::QueueObserver: return s.observers_.Queue(id) ? 0 : static_cast<int>(RuntimeStatus::StaleDocument);
      default: return static_cast<int>(RuntimeStatus::InvalidArgument);
    }
    return 0;
  } catch (...) {
    return static_cast<int>(RuntimeStatus::Panic);
  }
}

void WebSession::ScheduleLoad(std::uint64_t realm) { document_.ScheduleLoad(realm); }
