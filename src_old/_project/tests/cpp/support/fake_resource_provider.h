#pragma once
#include "resource_abi.h"
#include <map>
#include <memory>
#include <string>
#include <thread>
#include <vector>

namespace pyv8c::tests {
struct PortDeleter { void operator()(OperationPort* port) const { pyv8c_port_destroy(port); } };
using OwnedPort = std::unique_ptr<OperationPort, PortDeleter>;
// Controlled test provider: no URLs are fetched, and no hidden executor exists.
class FakeResourceProvider {
 public:
  enum class Mode { Pending, Inline, Reject, PartialFailure };
  struct Request {
    std::string url, method;
    std::vector<std::pair<std::string, std::string>> headers;
    std::vector<std::uint8_t> body;
  };
  ResourceProviderCallbacks Callbacks();
  OwnedPort ClonePort(std::uint64_t id) const;
  const Request& Snapshot(std::uint64_t id) const;
  std::size_t Pending() const { return jobs_.size(); }
  Mode mode = Mode::Pending;
  int cancel_error = 0, release_error = 0, close_error = 0;
  std::uint64_t starts = 0, cancellations = 0, releases = 0, closes = 0;
  bool owner_ok = true;
 private:
  struct Job { std::uint64_t id; OwnedPort port; Request request; };
  static std::int32_t Start(void*, const ResourceRequestView*, const OperationPort*, void**);
  static std::int32_t Cancel(void*, void*);
  static std::int32_t Release(void*, void*);
  static std::int32_t Close(void*);
  void CheckOwner();
  const std::thread::id owner_ = std::this_thread::get_id();
  std::map<std::uint64_t, std::unique_ptr<Job>> jobs_;
};
}
