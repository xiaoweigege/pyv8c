#include "web/web_session.h"
#include "web/bindings/conversions.h"
#include <stdexcept>

using namespace webv8;
void WebSession::FetchFrame(const NavigationPlan& plan) {
  const auto node = plan.node;
  auto deliver = [this, node, realm = plan.realm, sequence = plan.sequence](int, const HttpResponseView& response) {
    std::vector<NavigationHeader> headers;
    headers.reserve(response.headers.size());
    for (auto [name, value] : response.headers)
      headers.push_back({HostBytes::From(name), HostBytes::From(value)});
    Navigation result(this, {NavigationOp::Response, response.status, realm, node, sequence,
                             0, HostBytes::From(response.url), HostBytes::From(response.body),
                             headers.data(), headers.size()});
    if (result.action == NavigationAction::Queue) QueueCommit(result);
  };
  std::uint64_t request = 0;
  const auto page = host_->RealmPage(plan.realm);
  if (!page.id) throw std::runtime_error("iframe page handle is unavailable");
  if (int status = resources_.Fetch(page, {plan.url.data, plan.url.len},
                                {plan.base.data, plan.base.len}, plan.deadline, request, deliver))
    return deliver(status, {});
  NavigationInput bind{NavigationOp::BindTransport, 0, plan.realm, node, plan.sequence};
  bind.request = request;
  Navigation bound(this, bind);
  if (bound.cancel) resources_.Cancel(bound.cancel);
}

void WebSession::FinishFrame(const NavigationPlan& plan) {
  auto parent = host_->GetRealm(plan.parent);
  if (parent.IsEmpty()) return;
  v8::Context::Scope scope(parent);
  events_.DispatchEvent(parent, plan.node, "load");
}
