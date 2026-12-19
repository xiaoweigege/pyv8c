#include "runtime/completion_queue.h"

std::unique_ptr<CompletionToken> CallbackQueue::NewToken(std::uint64_t key) {
  std::lock_guard lock(state->mutex);
  if (state->closed) return {};
  return std::make_unique<CompletionToken>(CompletionToken{
      state, std::make_shared<std::list<std::uint64_t>>(1, key)});
}

void CompletionToken::Notify() const noexcept {
  // Reserve the node at registration. Completion cannot allocate or enter V8.
  std::lock_guard lock(state->mutex);
  if (state->closed) return;
  state->keys.splice(state->keys.end(), *key);
}

void CallbackQueue::Drain(std::list<std::uint64_t>& ready) {
  std::lock_guard lock(state->mutex);
  ready.splice(ready.end(), state->keys);
}

void CallbackQueue::Close() {
  std::lock_guard lock(state->mutex);
  state->closed = true;
}

namespace {
void NotifyCompletion(std::uintptr_t pointer) {
  reinterpret_cast<CompletionToken *>(pointer)->Notify();
}
void ReleaseCompletion(std::uintptr_t pointer) {
  delete reinterpret_cast<CompletionToken *>(pointer);
}
}
int CompletionToken::Bind(OperationWaiter *waiter, std::unique_ptr<CompletionToken> token) {
  // Rust owns the token even when subscription fails.
  return pyv8c_waiter_subscribe(waiter, NotifyCompletion, ReleaseCompletion,
                               reinterpret_cast<std::uintptr_t>(token.release()));
}
