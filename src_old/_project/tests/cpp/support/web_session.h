#pragma once
#include "web/web_session.h"
#include <iostream>

struct WebSessionTestAccess {
  static bool NoCallbacks(WebSession& web) {
    return web.events_.callbacks_.empty() && web.events_.event_objects_.empty() &&
           web.timers_.entries_.empty() && web.observers_.observers_.empty();
  }
  static auto Observers(WebSession& web) { return web.observers_.observers_.size(); }
  static auto Handles(WebSession& web) { return web.callback_data_.size(); }
  static void FailCleanup(WebSession& web) { web.release_failed_ = true; }
  static auto Id(WebSession& session, v8::Local<v8::Value> value) { return session.Unwrap(value); }
  static void Wrap(WebSession& session, std::uint64_t id) { session.Wrap(id); }
  static auto& Objects(WebSession& session) { return session.objects_; }
  static auto RuntimeOf(WebSession& session) { return session.runtime_; }

  static bool NestedResult(WebSession& web, v8::Local<v8::Context> context) {
    v8::Context::Scope scope(context);
    auto* isolate = web.isolate_;
    v8::Local<v8::Value> document;
    if (!context->Global()->Get(context, v8::String::NewFromUtf8Literal(isolate, "document")).ToLocal(&document))
      return false;
    const auto id = web.Unwrap(document);
    static constexpr std::uint16_t key[] = {'_', '_', 'p', 'r', 'o', 't', 'o', '_', '_'};
    const WebItem data[] = {{ResultTag::Object, 1}, {ResultTag::String, 9, 0, key},
                            {ResultTag::Array, 3}, {ResultTag::Node, 0, id},
                            {ResultTag::Node, 0, id}, {ResultTag::Null}};
    std::span<const WebItem> truncated(data, 4), items(data);
    if (!web.ReadWebValue(context, truncated).IsEmpty()) return false;
    v8::Local<v8::Value> value;
    return web.ReadWebValue(context, items).ToLocal(&value) && items.empty() &&
        context->Global()->CreateDataProperty(context, v8::String::NewFromUtf8Literal(isolate, "nested"),
                                              value).FromMaybe(false);
  }

  static bool Evaluate(WebSession& session, v8::Local<v8::Context> context, const char* source,
                            const std::string& expected) {
    if (session.closed_ || session.owner_ != std::this_thread::get_id()) return false;
    if (!session.host_->FindRealm(context)) return false;
    const auto result = session.host_->Evaluate(context, source);
    if (result.state != ExecutionState::Completed || result.value != expected) {
      std::cerr << "evaluation mismatch: status=" << result.status << " value=" << result.value
                << " error=" << result.error << " expected=" << expected << '\n';
      return false;
    }
    return true;
  }
};
