#pragma once

#include <cstddef>
#include <memory>
#include <thread>
#include <utility>

namespace v8 { class Platform; }

// Process-wide V8 initialization. V8 cannot be initialized again after Dispose.
// Hosts may be created on independent owner threads. They must all be closed
// before the initialization thread can release the platform.
class V8Platform final {
 public:
  explicit V8Platform(const char* executable_path);
  ~V8Platform();
  V8Platform(const V8Platform&) = delete;
  V8Platform& operator=(const V8Platform&) = delete;
  class Lease final {
   public:
    Lease(const Lease&) = delete;
    Lease& operator=(const Lease&) = delete;
    Lease(Lease&& other) noexcept : owner_(std::exchange(other.owner_, nullptr)) {}
    ~Lease() { Reset(); }
    void Reset() noexcept;
    v8::Platform* Get() const noexcept { return owner_ ? owner_->platform_.get() : nullptr; }

   private:
    friend class V8Platform;
    explicit Lease(V8Platform& owner) : owner_(&owner) {}
    V8Platform* owner_;
  };

  [[nodiscard]] Lease Acquire();
  bool InUse() const;
  bool Close();

 private:
  const std::thread::id owner_ = std::this_thread::get_id();
  std::unique_ptr<v8::Platform> platform_;
  std::size_t hosts_ = 0;
  bool closed_ = false;
};
