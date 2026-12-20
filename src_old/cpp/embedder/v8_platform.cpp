#include "embedder/v8_platform.h"
#include "embedder/abi_validation.h"
#include "libplatform/libplatform.h"
#include "v8.h"
#include <mutex>

namespace {
enum class ProcessState { Fresh, Live, Finished };
ProcessState process_state = ProcessState::Fresh;
std::mutex process_mutex;

}

V8Platform::V8Platform(const char* executable_path) {
  std::lock_guard lock(process_mutex);
  if (process_state != ProcessState::Fresh)
    throw std::logic_error("V8 environment already initialized or disposed");
  ValidateRuntimeAbi();
  if (!v8::V8::InitializeICUDefaultLocation(executable_path))
    throw InitializationError(7, "ICU initialization failed");
  v8::V8::InitializeExternalStartupData(executable_path);
  platform_ = v8::platform::NewDefaultPlatform();
  if (!platform_) throw std::bad_alloc();
  v8::V8::InitializePlatform(platform_.get());
  // Keep the live isolate's page pool, but return its pages at teardown
  // instead of retaining them for unrelated future page groups.
  v8::V8::SetFlagsFromString("--no-memory-pool-share-memory-on-teardown");
  if (!v8::V8::Initialize()) {
    process_state = ProcessState::Finished;
    v8::V8::DisposePlatform();
    throw InitializationError(1, "V8 initialization failed");
  }
  process_state = ProcessState::Live;
}

V8Platform::~V8Platform() {
  if (!Close()) std::terminate();
}

V8Platform::Lease V8Platform::Acquire() {
  std::lock_guard lock(process_mutex);
  if (closed_) throw std::logic_error("V8 platform is closed");
  ++hosts_;
  return Lease(*this);
}

void V8Platform::Lease::Reset() noexcept {
  if (!owner_) return;
  std::lock_guard lock(process_mutex);
  --owner_->hosts_;
  owner_ = nullptr;
}

bool V8Platform::InUse() const {
  std::lock_guard lock(process_mutex);
  return hosts_ != 0;
}

bool V8Platform::Close() {
  if (owner_ != std::this_thread::get_id()) return false;
  std::lock_guard lock(process_mutex);
  if (hosts_ != 0) return false;
  if (closed_) return true;
  if (!v8::V8::Dispose()) return false;
  v8::V8::DisposePlatform();
  platform_.reset();
  closed_ = true;
  process_state = ProcessState::Finished;
  return true;
}
