#include "embedder/platform_service.h"
#include "embedder/abi_validation.h"
#include "host_abi.h"
#include "runtime_abi.h"
#include <condition_variable>
#include <filesystem>
#include <mutex>
#include <thread>

namespace {
enum class State { Uninitialized, Starting, Running, Stopping, Stopped, Failed };

struct Service {
  std::mutex mutex;
  std::condition_variable changed;
  std::thread thread;
  State state = State::Uninitialized;
  V8Platform* platform = nullptr;
  int status = 0;

  void Publish(State next) {
    state = next;
    changed.notify_all();
  }

  void Run(const std::string& executable) noexcept {
    int failure;
    try {
      V8Platform engine(executable.c_str());
      std::unique_lock lock(mutex);
      platform = &engine;
      Publish(State::Running);
      changed.wait(lock, [this] { return state == State::Stopping; });
      platform = nullptr;
      // The owner destroys V8 outside the service lock. Stopping prevents
      // new leases until the joining caller publishes Stopped.
      lock.unlock();
      return;
    } catch (const InitializationError& error) {
      failure = error.status();
    } catch (...) {
      failure = static_cast<int>(RuntimeStatus::Panic);
    }
    std::lock_guard lock(mutex);
    status = failure;
    Publish(State::Failed);
  }

  void AwaitStartup(std::unique_lock<std::mutex>& lock) {
    changed.wait(lock, [this] { return state != State::Starting; });
    // Failed is published as the worker's last action under this mutex.
    if (state == State::Failed && thread.joinable()) thread.join();
  }
} service;
}

V8Platform::Lease AcquireV8Platform() {
  std::lock_guard lock(service.mutex);
  if (service.state != State::Running)
    throw std::logic_error("native platform is not running");
  return service.platform->Acquire();
}

extern "C" std::int32_t engine_initialize(const char* directory) {
  if (!directory) return static_cast<int>(RuntimeStatus::InvalidArgument);
  try {
    std::unique_lock lock(service.mutex);
    if (service.state == State::Uninitialized) {
      auto executable = (std::filesystem::u8path(directory) / "native-host.exe").string();
      service.thread = std::thread(&Service::Run, &service, std::move(executable));
      service.state = State::Starting;
    }
    service.AwaitStartup(lock);
    if (service.state == State::Failed) return service.status;
    return service.state == State::Running ? 0 : static_cast<int>(RuntimeStatus::Closed);
  } catch (...) {
    return static_cast<int>(RuntimeStatus::Panic);
  }
}

extern "C" std::int32_t engine_shutdown() {
  try {
    std::unique_lock lock(service.mutex);
    service.AwaitStartup(lock);
    service.changed.wait(lock, [] { return service.state != State::Stopping; });
    if (service.state == State::Running) {
      if (service.platform->InUse()) return static_cast<int>(RuntimeStatus::Pending);
      service.Publish(State::Stopping);
      lock.unlock();
      service.thread.join();
      lock.lock();
    }
    if (service.state != State::Failed) service.Publish(State::Stopped);
    return service.status;
  } catch (...) {
    return static_cast<int>(RuntimeStatus::Panic);
  }
}
