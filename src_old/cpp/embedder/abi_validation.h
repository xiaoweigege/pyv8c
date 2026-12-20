#pragma once
#include <stdexcept>

class InitializationError final : public std::runtime_error {
 public:
  InitializationError(int status, const char* message)
      : std::runtime_error(message), status_(status) {}
  int status() const { return status_; }
 private:
  int status_;
};

void ValidateRuntimeAbi();
