#include "web/document/document_engine.h"
#include "idl/window_context.h"
#include "web/bindings/conversions.h"
#include "web/web_session.h"
#include <stdexcept>

using namespace webv8;

std::int32_t DocumentEngine::StartDocumentFetch(
    void *data, std::uint64_t id, std::uint64_t deadline, std::uint64_t node,
    HostBytes url, HostBytes base, std::uint64_t *request) noexcept {
  try {
    auto &session = *static_cast<WebSession *>(data);
    auto deliver = [&session, id, node](int, const HttpResponseView &response) {
      if (pyv8c_document_response(session.runtime_, &session.adapter_, id,
                                  node, response.status, HostBytes::From(response.url),
                                  HostBytes::From(response.body)))
        session.release_failed_ = true;
    };
    return session.resources_.Fetch(session.host_->RealmPage(id),
                                    {url.data, url.len}, {base.data, base.len},
                                    deadline, *request, deliver);
  } catch (...) {
    return static_cast<int>(RuntimeStatus::Panic);
  }
}

std::int32_t DocumentEngine::Cancel(void *data, const std::uint64_t *requests,
                                    std::size_t count) noexcept {
  auto &resources = static_cast<WebSession *>(data)->resources_;
  int status = 0;
  for (std::size_t i = 0; i < count; ++i) {
    try {
      resources.Cancel(requests[i]);
    } catch (...) {
      status = static_cast<int>(RuntimeStatus::Panic);
    }
  }
  return status;
}

void DocumentEngine::Drive(std::uint64_t id, DocumentTurn turn) {
  if (pyv8c_document_drive(session_.runtime_, &session_.adapter_, id, turn))
    session_.release_failed_ = true;
}

void DocumentEngine::ScheduleLoad(std::uint64_t id) {
  Drive(id, DocumentTurn::Schedule);
}

std::int32_t DocumentEngine::Queue(void *opaque, std::uint64_t id,
                                   std::uint64_t deadline) noexcept {
  try {
    auto &session = *static_cast<WebSession *>(opaque);
    auto context = session.host_->GetRealm(id);
    if (context.IsEmpty())
      return static_cast<int>(RuntimeStatus::StaleDocument);
    v8::Context::Scope scope(context);
    auto data = session.SessionData();
    v8::Local<v8::Function> callback;
    if (!v8::Function::New(context, ContinueLoad, data).ToLocal(&callback))
      return static_cast<int>(RuntimeStatus::Panic);
    return session.host_->QueueCallback(id, callback, deadline);
  } catch (...) {
    return static_cast<int>(RuntimeStatus::Panic);
  }
}

void DocumentEngine::ContinueLoad(
    const v8::FunctionCallbackInfo<v8::Value> &info) {
  auto data = info.Data().As<v8::Object>();
  auto *active_session = static_cast<WebSession *>(
      data->GetAlignedPointerFromInternalField(0, kWebSessionTag));
  if (!active_session || active_session->closed_)
    return;
  try {
    active_session->document_.Drive(active_session->RealmId(), DocumentTurn::Resume);
  } catch (const std::exception &e) {
    Error(info.GetIsolate(), e.what(), "InvalidStateError");
  }
}

HostOutcome
DocumentEngine::ExecuteHostAction(void *data,
                                  const HostActionView *action) noexcept {
  try {
    auto &session = *static_cast<WebSession *>(data);
    auto isolate = session.isolate_;
    auto context = session.host_->GetRealm(action->realm);
    if (context.IsEmpty())
      return HostOutcome::HostFailure;
    v8::Context::Scope scope(context);
    if (isolate->IsExecutionTerminating())
      return HostOutcome::Terminated;
    switch (action->kind) {
    case HostActionKind::ExecuteClassic:
      return ScriptExecutor::Classic(context, *action);
    case HostActionKind::DispatchEvent: {
      std::string type(action->source.data, action->source.len);
      session.events_.DispatchEvent(context, action->node, type.c_str());
      break;
    }
    default:
      return HostOutcome::HostFailure;
    }
    return isolate->IsExecutionTerminating() ? HostOutcome::Terminated
                                             : HostOutcome::Completed;
  } catch (...) {
  }
  return HostOutcome::HostFailure;
}
