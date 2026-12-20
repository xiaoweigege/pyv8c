#pragma once
#include "execution_abi.h"
#include <chrono>
#include <memory>
#include <mutex>
#include <thread>
#include <vector>

namespace v8 { class Isolate; }
class InspectorControl;

// Shared by live executors. Only the owner arms/disarms its stack ticket.
class Watchdog final {
 public:
  using Clock = std::chrono::steady_clock;
  static std::shared_ptr<Watchdog> Acquire();
  ~Watchdog();
  class Ticket final {
   public:
    Ticket(Watchdog&, v8::Isolate*, Clock::time_point, const ExecutionControl*, InspectorControl*);
    ~Ticket();
    Ticket(const Ticket&) = delete;
    Ticket& operator=(const Ticket&) = delete;
    std::uint32_t Stop();
   private:
    friend class Watchdog;
    Watchdog& monitor_;
    v8::Isolate* isolate_;
    Clock::time_point deadline_;
    const ExecutionControl* control_;
    InspectorControl* inspector_;
    std::uint32_t reason_ = 0;
    bool armed_ = true;
  };
 private:
  Watchdog();
  void Run();
  std::mutex mutex_;
  std::vector<Ticket*> tickets_;
  Clock::time_point wake_at_ = Clock::time_point::max();
  bool closing_ = false;
  std::thread worker_;
};
