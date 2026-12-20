#include "embedder/platform.h"

#include <libplatform/libplatform.h>
#include <mutex>
#include <stdexcept>

namespace pyv8c {
Platform::Platform(const char* icu_file) {
  static std::mutex mutex;
  static bool initialized = false;
  std::lock_guard guard(mutex);
  if (initialized) throw std::logic_error("Cannot initialize V8 twice");
  if (!icu_file || !v8::V8::InitializeICU(icu_file))
    throw std::runtime_error("Failed to initialize V8 ICU data");
  platform_ = v8::platform::NewDefaultPlatform();
  if (!platform_) throw std::bad_alloc();
  initialized = true;
  v8::V8::InitializePlatform(platform_.get());
  v8::V8::SetFlagsFromString("--no-memory-pool-share-memory-on-teardown");
  if (!v8::V8::Initialize()) {
    v8::V8::DisposePlatform();
    throw std::runtime_error("Failed to initialize V8");
  }
}

Platform::~Platform() {
  if (InUse() || owner_ != std::this_thread::get_id() || !v8::V8::Dispose()) std::terminate();
  v8::V8::DisposePlatform();
}
}  // namespace pyv8c
