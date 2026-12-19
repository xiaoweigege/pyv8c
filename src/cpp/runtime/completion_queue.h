#pragma once
#include "scheduler_abi.h"
#include <list>
#include <memory>
#include <mutex>

// Only keys cross threads. Tokens can outlive the queue's ABI handle.
struct CompletionState {
  std::mutex mutex;
  std::list<std::uint64_t> keys;
  bool closed = false;
};
struct CompletionToken;
struct CallbackQueue {
  void Close();
  void Drain(std::list<std::uint64_t>& ready);
  std::unique_ptr<CompletionToken> NewToken(std::uint64_t key);
  std::shared_ptr<CompletionState> state = std::make_shared<CompletionState>();
};
struct CompletionToken {
  std::shared_ptr<CompletionState> state;
  std::shared_ptr<std::list<std::uint64_t>> key;
  void Notify() const noexcept;
  static int Bind(OperationWaiter*, std::unique_ptr<CompletionToken>);
};
