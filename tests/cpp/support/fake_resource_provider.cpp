#include "support/fake_resource_provider.h"

namespace pyv8c::tests {
namespace {
std::string Text(ResourceBytes value) {
  return value.len ? std::string(reinterpret_cast<const char*>(value.data), value.len) : std::string();
}
}
ResourceProviderCallbacks FakeResourceProvider::Callbacks() { return {this, Start, Cancel, Release, Close}; }
void FakeResourceProvider::CheckOwner() { owner_ok = owner_ok && owner_ == std::this_thread::get_id(); }
OwnedPort FakeResourceProvider::ClonePort(std::uint64_t id) const {
  OperationPort* result = nullptr;
  if (pyv8c_port_clone(jobs_.at(id)->port.get(), &result) != 0) return {};
  return OwnedPort(result);
}
const FakeResourceProvider::Request& FakeResourceProvider::Snapshot(std::uint64_t id) const {
  return jobs_.at(id)->request;
}
std::int32_t FakeResourceProvider::Start(void* context, const ResourceRequestView* request,
                                        const OperationPort* port, void** out) {
  auto& self = *static_cast<FakeResourceProvider*>(context); self.CheckOwner();
  const auto id = ++self.starts;
  if (self.mode == Mode::Reject) return 71;
  auto job = std::make_unique<Job>(); job->id = id;
  OperationPort* clone = nullptr;
  const auto status = pyv8c_port_clone(port, &clone);
  if (status) return status;
  job->port.reset(clone);
  job->request.url = Text(request->url); job->request.method = Text(request->method);
  for (std::size_t n = 0; n < request->headers_len; ++n)
    job->request.headers.emplace_back(Text(request->headers[n].name), Text(request->headers[n].value));
  if (request->body.len) job->request.body.assign(request->body.data, request->body.data + request->body.len);
  *out = job.get(); self.jobs_.emplace(id, std::move(job));
  if (self.mode == Mode::Inline || self.mode == Mode::PartialFailure) {
    const std::uint8_t body[] = {'o','k'};
    const auto posted = pyv8c_port_finish(port, 0, body, sizeof(body));
    if (posted) return posted;
  }
  return self.mode == Mode::PartialFailure ? 72 : 0;
}
std::int32_t FakeResourceProvider::Cancel(void* context, void*) {
  auto& self = *static_cast<FakeResourceProvider*>(context); self.CheckOwner();
  ++self.cancellations; return self.cancel_error;
}
std::int32_t FakeResourceProvider::Release(void* context, void* value) {
  auto& self = *static_cast<FakeResourceProvider*>(context); self.CheckOwner();
  const auto id = static_cast<Job*>(value)->id; ++self.releases;
  self.jobs_.erase(id); return self.release_error;
}
std::int32_t FakeResourceProvider::Close(void* context) {
  auto& self = *static_cast<FakeResourceProvider*>(context); self.CheckOwner();
  ++self.closes; return self.close_error;
}
}
