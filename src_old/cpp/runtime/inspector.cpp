#include "runtime/inspector.h"
#include <cstring>
namespace {
v8_inspector::StringView View(const char* value) {
  return {reinterpret_cast<const std::uint8_t*>(value), std::strlen(value)};
}
}
bool InspectorControl::WaitPaused(std::chrono::milliseconds timeout) {
  std::unique_lock lock(mutex_);
  return wake_.wait_for(lock, timeout, [this] { return paused_; });
}
void InspectorControl::Resume() {
  std::lock_guard lock(mutex_); resume_ = true; wake_.notify_all();
}
HostInspector::HostInspector(v8::Isolate* isolate) : isolate_(isolate),
    inspector_(v8_inspector::V8Inspector::create(isolate, this)) {
  session_ = inspector_->connectShared(1, this, {}, v8_inspector::V8Inspector::kFullyTrusted,
      v8_inspector::V8Inspector::kNotWaitingForDebugger);
  Dispatch("{\"id\":1,\"method\":\"Debugger.enable\"}");
}
void HostInspector::Dispatch(const char* command) { session_->dispatchProtocolMessage(View(command)); }
void HostInspector::ContextCreated(v8::Local<v8::Context> context) {
  inspector_->contextCreated(v8_inspector::V8ContextInfo(context, 1, View("native-runtime")));
}
void HostInspector::ContextDestroyed(v8::Local<v8::Context> context) { inspector_->contextDestroyed(context); }
void HostInspector::PauseNext() { session_->schedulePauseOnNextStatement(View("host"), {}); }
void InspectorControl::Interrupt() {
  std::lock_guard lock(mutex_);
  interrupted_ = true;
  wake_.notify_all();
}
void InspectorControl::ClearInterrupt() {
  std::lock_guard lock(mutex_);
  interrupted_ = false;
}
void HostInspector::runMessageLoopOnPause(int) {
  {
    std::unique_lock lock(control_->mutex_);
    control_->paused_ = true;
    control_->wake_.notify_all();
    control_->wake_.wait(lock, [&] { return control_->resume_ || control_->interrupted_; });
  }
  Dispatch("{\"id\":2,\"method\":\"Debugger.resume\"}");
  std::lock_guard lock(control_->mutex_); control_->paused_ = false; control_->resume_ = false;
}
void HostInspector::quitMessageLoopOnPause() { control_->Resume(); }
