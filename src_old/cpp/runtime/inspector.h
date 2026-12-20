#pragma once
#include "v8-inspector.h"
#include "v8.h"
#include "execution_abi.h"
#include <condition_variable>
#include <mutex>
#include <vector>

// Ordinary-data control survives a paused stack. It can only resume; it cannot
// evaluate JS or dispatch arbitrary protocol commands from another thread.
class InspectorControl final {
 public:
  bool WaitPaused(std::chrono::milliseconds timeout);
  void Resume();
  void Interrupt();
  void ClearInterrupt();
 private:
  friend class HostInspector;
  std::mutex mutex_;
  std::condition_variable wake_;
  bool paused_ = false, resume_ = false, interrupted_ = false;
};
class HostInspector final : public v8_inspector::V8InspectorClient,
                            public v8_inspector::V8Inspector::Channel {
 public:
  explicit HostInspector(v8::Isolate*);
  void ContextCreated(v8::Local<v8::Context>);
  void ContextDestroyed(v8::Local<v8::Context>);
  void PauseNext();
  std::shared_ptr<InspectorControl> control() { return control_; }
  void runMessageLoopOnPause(int) override;
  void quitMessageLoopOnPause() override;
  void sendResponse(int, std::unique_ptr<v8_inspector::StringBuffer>) override {}
  void sendNotification(std::unique_ptr<v8_inspector::StringBuffer>) override {}
  void flushProtocolNotifications() override {}
 private:
  void Dispatch(const char*);
  v8::Isolate* isolate_;
  std::shared_ptr<InspectorControl> control_ = std::make_shared<InspectorControl>();
  std::unique_ptr<v8_inspector::V8Inspector> inspector_;
  std::shared_ptr<v8_inspector::V8InspectorSession> session_;
};
