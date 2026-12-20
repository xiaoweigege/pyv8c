#pragma once
#include "v8.h"
#if defined(_MSC_VER) && !defined(__clang__)
#include <intrin.h>
#define __builtin_frame_address(level) _AddressOfReturnAddress()
#endif
#include "cppgc/cross-thread-persistent.h"
#if defined(_MSC_VER) && !defined(__clang__)
#undef __builtin_frame_address
#endif

class MicrotaskStorage {
 public:
  explicit MicrotaskStorage(v8::Isolate* isolate)
      : queue(v8::MicrotaskQueue::New(isolate, v8::MicrotasksPolicy::kExplicit)) {}
  cppgc::subtle::CrossThreadPersistent<v8::MicrotaskQueue> queue;
};
