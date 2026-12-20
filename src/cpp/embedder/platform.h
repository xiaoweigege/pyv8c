#pragma once

#include <memory>
#include <thread>
#include <v8.h>

namespace pyv8c {
// Construct once per process. The platform outlives every engine lease.
class Platform final {
 public:
  explicit Platform(const char* icu_file);
  ~Platform();
  Platform(const Platform&) = delete;
  Platform& operator=(const Platform&) = delete;
  [[nodiscard]] std::shared_ptr<v8::Platform> Acquire() const { return platform_; }
  [[nodiscard]] bool InUse() const { return platform_.use_count() > 1; }

 private:
  std::thread::id owner_ = std::this_thread::get_id();
  std::shared_ptr<v8::Platform> platform_;
};
}  // namespace pyv8c
