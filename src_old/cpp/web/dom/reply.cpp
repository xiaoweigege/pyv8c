#include "web/web_session.h"
#include "web/bindings/conversions.h"

using namespace webv8;

WebSession::Reply::Reply(WebSession* s, DomRequest request)
    : session(s), operation(request.op), status(pyv8c_dom_call(s->runtime_, &request, &value, &s->adapter_)) {}
WebSession::Reply::~Reply() {
  if (operation == DomOperation::TakeObserverRecords) {
    for (std::size_t n=0;n<value.ids_len;++n) if (value.ids[n]) {
      Reply release(session, {DomOperation::ReleaseObject, value.ids[n]});
      if (release.status) session->release_failed_ = true;
    }
  }
  pyv8c_dom_reply_free(&value);
}
bool WebSession::Reply::Check() { return session->CheckDomStatus(status); }

bool WebSession::CheckDomStatus(int status) {
  if (!status) return true;
  if (!isolate_->IsExecutionTerminating())
    Error(isolate_, "native DOM operation failed", pyv8c_dom_error_name(status));
  return false;
}
