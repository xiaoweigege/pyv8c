#pragma once
#include "bridge/state.h"
#include <algorithm>
#include <optional>

namespace pyv8c::bridge {
class ServiceInputs {
 public:
  ServiceInputs(std::span<const Parameter> params, Id supplied)
      : params_(params),
        count_(!params.empty() && (params.back().flags & Parameter::Variadic)
                   ? std::max(static_cast<Id>(params.size()) - 1, supplied)
                   : static_cast<Id>(params.size())),
        inputs_(count_), strings_(count_) {}

  bool Read(State&, const Info&);
  std::span<const ServiceInput> values() { return {inputs_.data(), count_}; }

 private:
  // Inline storage is a fast path only. Overflow arrays are sized once so
  // conversion reentry and long argument lists cannot invalidate text spans.
  template <class T>
  class CallBuffer {
   public:
    explicit CallBuffer(size_t n) {
      if (n > std::size(local_)) extra_ = std::make_unique<T[]>(n);
    }
    T* data() { return extra_ ? extra_.get() : local_; }
    T& operator[](size_t i) { return data()[i]; }

   private:
    T local_[4]{};
    std::unique_ptr<T[]> extra_;
  };
  std::span<const Parameter> params_;
  Id count_;
  CallBuffer<ServiceInput> inputs_;
  CallBuffer<std::optional<v8::String::Value>> strings_;
};
}  // namespace pyv8c::bridge
