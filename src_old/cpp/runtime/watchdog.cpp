#include "runtime/watchdog.h"
#include "runtime/inspector.h"
#include <algorithm>

std::shared_ptr<Watchdog> Watchdog::Acquire() {
  static std::mutex mutex;
  static std::weak_ptr<Watchdog> current;
  std::lock_guard lock(mutex);
  auto monitor = current.lock();
  if (!monitor) {
    monitor.reset(new Watchdog);
    current = monitor;
  }
  return monitor;
}

Watchdog::Watchdog() : worker_([this] { Run(); }) {}
Watchdog::~Watchdog() {
  {
    std::lock_guard lock(mutex_);
    closing_ = true;
  }
  pyv8c_interrupt_wake();
  worker_.join();
}

Watchdog::Ticket::Ticket(Watchdog& monitor, v8::Isolate* isolate, Clock::time_point deadline,
                         const ExecutionControl* control, InspectorControl* inspector)
    : monitor_(monitor), isolate_(isolate), deadline_(deadline), control_(control), inspector_(inspector) {
  std::lock_guard lock(monitor_.mutex_);
  monitor_.tickets_.push_back(this);
  // A cancel can precede registration. An old, earlier deadline is a safe
  // upper bound on sleep even after its original ticket has been disarmed.
  if (deadline < monitor_.wake_at_ || pyv8c_execution_control_reason(control)) {
    monitor_.wake_at_ = std::min(deadline, monitor_.wake_at_);
    pyv8c_interrupt_wake();
  }
}

std::uint32_t Watchdog::Ticket::Stop() {
  std::lock_guard lock(monitor_.mutex_);
  std::erase(monitor_.tickets_, this);
  armed_ = false;
  if (inspector_) inspector_->ClearInterrupt();
  return reason_;
}
Watchdog::Ticket::~Ticket() {
  if (armed_ && Stop()) isolate_->CancelTerminateExecution();
}

void Watchdog::Run() {
  for (;;) {
    const auto epoch = pyv8c_interrupt_wait(0, 0);
    auto next = Clock::time_point::max();
    {
      std::lock_guard lock(mutex_);
      if (closing_) return;
      for (auto* ticket : tickets_) {
        if (ticket->reason_) continue;
        auto reason = pyv8c_execution_control_reason(ticket->control_);
        if (!reason && Clock::now() >= ticket->deadline_) reason = 3;
        if (!reason) {
          next = std::min(next, ticket->deadline_);
          continue;
        }
        // Stop takes this same lock: neither the borrowed control nor the
        // Isolate can be reused while this interrupt is still in flight.
        ticket->reason_ = reason;
        ticket->isolate_->TerminateExecution();
        if (ticket->inspector_) ticket->inspector_->Interrupt();
      }
      wake_at_ = next;
    }
    auto ns = UINT64_MAX;
    if (next != Clock::time_point::max()) {
      auto remaining = std::chrono::duration_cast<std::chrono::nanoseconds>(next - Clock::now());
      if (remaining.count() <= 0) continue;
      ns = static_cast<std::uint64_t>(remaining.count());
    }
    pyv8c_interrupt_wait(epoch, ns);
  }
}
