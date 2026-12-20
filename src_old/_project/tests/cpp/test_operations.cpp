#include "test_support.h"

#include <cstring>
#include <string_view>
#include <thread>

namespace pyv8c::tests {
namespace {
int Status(RuntimeStatus value) { return static_cast<int>(value); }
struct Reply {
  OperationReply value{};
  Reply() = default;
  Reply(const Reply&) = delete;
  ~Reply() { pyv8c_operation_reply_free(&value); }
};
OperationOptions Options(const TestPage& page) {
  static constexpr std::uint8_t label[] = {'t','i','c','k','e','t'};
  return {page.page, page.document, 0, label, sizeof(label),
          static_cast<std::uint32_t>(OperationKind::Embedder), kOperationDocumentBound};
}
bool Bytes(const std::uint8_t* data, std::size_t length, std::string_view expected) {
  return length == expected.size() && (length == 0 || (data && std::memcmp(data, expected.data(), length) == 0));
}
}

bool ExerciseOperations(V8Runtime& host) {
  const auto page = MakeTestPage(host), sibling = MakeTestPage(host);
  auto options = Options(page);
  std::uint64_t before = 0, after = 0;
  if (host.OperationTime(&before) != 0 || host.OperationTime(&after) != 0 || after < before) return false;

  for (int repeat = 0; repeat < 5; ++repeat) {
    OperationHandle operation{};
    if (host.SubmitOperation(options, &operation) != 0) return false;
    Reply result;
    if (host.TakeOperation(operation, &result.value) != Status(RuntimeStatus::Pending)) return false;
    std::uint8_t data[] = {'o', 'k', 0, 'x'};
    if (host.FinishOperation(operation, 0, data, sizeof(data)) != 0) return false;
    data[0] = 'X';
    if (host.FinishOperation(operation, 42, data, sizeof(data)) != Status(RuntimeStatus::AlreadySettled) ||
        host.CancelOperation(operation) != Status(RuntimeStatus::AlreadySettled) ||
        host.TakeOperation(operation, &result.value) != 0 ||
        result.value.info.state != static_cast<std::uint32_t>(OperationState::Completed) ||
        !Bytes(result.value.data, result.value.data_len, std::string_view("ok\0x", 4)) ||
        !Bytes(result.value.label, result.value.label_len, "ticket")) return false;
    Reply duplicate;
    if (host.TakeOperation(operation, &duplicate.value) != Status(RuntimeStatus::Closed)) return false;

    if (host.SubmitOperation(options, &operation) != 0 || host.CancelOperation(operation) != 0 ||
        host.FinishOperation(operation, 0, data, sizeof(data)) != Status(RuntimeStatus::AlreadySettled)) return false;
    Reply cancelled;
    if (host.TakeOperation(operation, &cancelled.value) != 0 ||
        cancelled.value.info.reason != static_cast<std::uint32_t>(CancelReason::Explicit)) return false;
  }

  OperationHandle failed{};
  if (host.SubmitOperation(options, &failed) != 0 ||
      host.FinishOperation(failed, 42, reinterpret_cast<const std::uint8_t*>("failure"), 7) != 0) return false;
  Reply failure;
  if (host.TakeOperation(failed, &failure.value) != 0 ||
      failure.value.info.state != static_cast<std::uint32_t>(OperationState::Failed) ||
      failure.value.info.error != 42 || !Bytes(failure.value.data, failure.value.data_len, "failure")) return false;

  OperationHandle stale_pending{}, stale_completed{}, owner_pending{}, sibling_pending{}, page_scoped{};
  auto unbound = options;
  unbound.document = {};
  unbound.flags = 0;
  if (host.SubmitOperation(options, &stale_pending) != 0 ||
      host.SubmitOperation(options, &stale_completed) != 0 ||
      host.SubmitOperation(Options(sibling), &sibling_pending) != 0 ||
      host.SubmitOperation(unbound, &page_scoped) != 0 ||
      host.FinishOperation(stale_completed, 0, nullptr, 0) != 0) return false;

  bool wrong_thread_rejected = false;
  std::thread foreign([&] {
    OperationInfo info{};
    wrong_thread_rejected = host.CancelOperation(stale_pending) == Status(RuntimeStatus::WrongThread) &&
        host.InspectOperation(stale_pending, &info) == Status(RuntimeStatus::WrongThread);
  });
  foreign.join();
  DocumentToken next{};
  if (!wrong_thread_rejected || host.ReplaceDocument(page.document, &next) != 0) return false;
  OperationInfo info{};
  if (host.InspectOperation(page_scoped, &info) != 0 ||
      info.state != static_cast<std::uint32_t>(OperationState::Pending)) return false;
  Reply invalid, invalidated;
  if (host.TakeOperation(stale_completed, &invalid.value) != Status(RuntimeStatus::StaleDocument) ||
      invalid.value.data != nullptr || host.TakeOperation(stale_pending, &invalidated.value) != 0 ||
      invalidated.value.info.reason != static_cast<std::uint32_t>(CancelReason::DocumentReplaced)) return false;
  options.document = next;
  if (host.SubmitOperation(options, &owner_pending) != 0 || host.CloseObject(page.profile) != 0) return false;
  for (auto operation : {owner_pending, page_scoped}) {
    Reply closed;
    if (host.TakeOperation(operation, &closed.value) != 0 ||
        closed.value.info.reason != static_cast<std::uint32_t>(CancelReason::OwnerClosed)) return false;
  }
  if (host.FinishOperation(sibling_pending, 0, nullptr, 0) != 0) return false;
  Reply survivor;
  if (host.TakeOperation(sibling_pending, &survivor.value) != 0 ||
      survivor.value.info.state != static_cast<std::uint32_t>(OperationState::Completed)) return false;
  std::uint64_t newly_settled = 99;
  OperationStats stats{};
  return host.SweepOperations(&newly_settled) == 0 && newly_settled == 0 &&
      host.CloseObject(page.browser) == 0 && host.CloseObject(sibling.browser) == 0 &&
      host.OperationsState(&stats) == 0 && stats.pending == 0 && stats.terminal == 0 &&
      stats.submitted == stats.consumed && host.RealmCount() == 0;
}
}
