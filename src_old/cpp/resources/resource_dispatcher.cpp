#include "resources/resource_dispatcher.h"
#include "runtime/operation_reply.h"
#include "runtime/v8_runtime.h"

namespace {
ResourceBytes Bytes(std::string_view value) {
  return {reinterpret_cast<const std::uint8_t*>(value.data()), value.size()};
}
}

int ResourceDispatcher::Fetch(ObjectHandle target, std::string_view url, std::string_view base,
                              std::uint64_t deadline, std::uint64_t& key, Handler handler,
                              PageResource kind) {
  if (key) return static_cast<int>(RuntimeStatus::AlreadySettled);
  auto pending = std::make_unique<Request>(std::move(handler));
  if (int status = pyv8c_page_resource_start(host_.runtime(), target, deadline, Bytes(url),
                                             Bytes(base), kind, &pending->load)) return status;
  const auto operation = pending->load.operation;
  try {
    if (active_.try_emplace(operation.id, std::move(pending)).second) {
      key = operation.id;
      return 0;
    }
  } catch (...) {
    host_.CancelOperation(operation);
    throw;
  }
  host_.CancelOperation(operation);
  return static_cast<int>(RuntimeStatus::AlreadySettled);
}

void ResourceDispatcher::Cancel(std::uint64_t key) {
  auto request = active_.extract(key);
  if (request) host_.CancelOperation(request.mapped()->load.operation);
}

void ResourceDispatcher::Deliver(std::uint64_t key) {
  auto request = active_.extract(key);
  if (!request) return;  // Cancelled or retired before this turn.
  ScopedOperationReply reply;
  int status = pyv8c_resource_ready_take(host_.runtime(), request.mapped()->load.operation, &reply);
  auto response = HttpResponseView::Decode(reply);
  if (!response && !status) {
    status = reply.info.reason == static_cast<unsigned>(CancelReason::Deadline)
                 ? static_cast<int>(RuntimeStatus::TimedOut)
                 : (reply.info.error ? reply.info.error : static_cast<int>(RuntimeStatus::Closed));
  }
  const HttpResponseView empty{};
  request.mapped()->deliver(status, response ? *response : empty);
}

void ResourceDispatcher::Close() {
  while (!active_.empty()) Cancel(active_.begin()->first);
}
