#pragma once
#include <map>
#include <memory>
#include <span>
#include <thread>
#include <vector>
#include "dom_abi.h"
#include "navigation_abi.h"
#include "binding_abi.h"
#include "web/bindings/adapters.h"
#include "web/events/event_registry.h"
#include "web/dom/observer_registry.h"
#include "web/timer_registry.h"
#include "web/fetch_registry.h"
#include "web/dom/object_registry.h"
#include "web/document/document_engine.h"
#include "resources/resource_dispatcher.h"
#include "runtime/v8_runtime.h"
#include "v8.h"

namespace window_plan { struct Policy; }

class WebSession final {
 public:
  explicit WebSession(V8Runtime&, window_plan::Policy* = nullptr);
  ~WebSession();
  WebSession(const WebSession&) = delete;
  WebSession& operator=(const WebSession&) = delete;
  friend void EventBinding(const v8::FunctionCallbackInfo<v8::Value>&);
  friend void TimerBinding(const v8::FunctionCallbackInfo<v8::Value>&);
  friend void PerformanceBinding(const v8::FunctionCallbackInfo<v8::Value>&);
  friend void ResourceBinding(const v8::FunctionCallbackInfo<v8::Value>&);
  friend bool DispatchRejection(v8::Local<v8::Context>, v8::Local<v8::Promise>, bool handled);
  bool Install(v8::Local<v8::Context>);
  struct Navigation : NavigationPlan {
    int status;
    Navigation(WebSession* session, const NavigationInput& input) : NavigationPlan{},
        status(pyv8c_navigation(session->runtime_, &input, this)) {}
    ~Navigation() { if (owner) pyv8c_navigation_free(owner); }
    Navigation(const Navigation&) = delete;
    Navigation& operator=(const Navigation&) = delete;
  };
  ResourceDispatcher& Resources() { return resources_; }
  int Commit(std::uint64_t& realm, std::uint64_t sequence);
  void ScheduleLoad(std::uint64_t);
  TimerRegistry& Timers() { return timers_; }
  bool Close();
  std::vector<std::uint64_t> Stats();

 private:
  std::vector<v8::Global<v8::FunctionTemplate>> interface_templates_;
  friend struct WebSessionTestAccess;
  friend class ObjectRegistry;
  friend class EventRegistry;
  friend class ObserverRegistry;
  friend class TimerRegistry;
  friend class FetchRegistry;
  friend class DocumentEngine;
  static void ConstructEvent(const v8::FunctionCallbackInfo<v8::Value>&, bool rejection);
  static WebSession* ActiveSession(v8::Local<v8::Context> context);
  static std::int32_t OpenWindow(void*, const NavigationPlan*, std::uint64_t*) noexcept;
  static std::int32_t Mount(void*, const NavigationPlan*, std::uint64_t) noexcept;
  bool InstallBindings(std::uint64_t realm, std::uint64_t document);
  void QueueCommit(const NavigationPlan&);
  void FinishFrame(const NavigationPlan&);
  static std::int32_t Effect(void*, WebEffect, std::uint64_t) noexcept;
  static std::int32_t Frame(void*, const NavigationPlan*) noexcept;
  void FetchFrame(const NavigationPlan&);
  void PublishChildren(std::uint64_t parent);
  void InstallFrame(const NavigationPlan&);
  void RemoveFrame(const NavigationPlan&);
  static void CommitFrame(const v8::FunctionCallbackInfo<v8::Value>&);
  struct Reply {
    WebSession* session;
    DomOperation operation;
    DomReply value{};
    int status;
    Reply(WebSession*, DomRequest);
    ~Reply();
    Reply(const Reply&) = delete;
    bool Check();
  };

  v8::Local<v8::Object> Wrap(std::uint64_t id) { return objects_.Wrap(id); }
  v8::Local<v8::Object> SessionData();
  v8::Local<v8::Object> Data(BindingOp op);
  std::uint64_t Unwrap(v8::Local<v8::Value> value) { return objects_.Unwrap(value); }
  std::uint64_t RealmId();
  static v8::FunctionCallback Handler(idl_abi::AdapterKind);
  template<auto invoke>
  static void Dispatch(const v8::FunctionCallbackInfo<v8::Value>&);
  void InvokeDocument(BindingOp, const v8::FunctionCallbackInfo<v8::Value>&, std::uint64_t);
  void InvokeFrame(BindingOp, const v8::FunctionCallbackInfo<v8::Value>&, std::uint64_t);
  bool CheckDomStatus(int status);
  v8::MaybeLocal<v8::Value> ReadWebValue(v8::Local<v8::Context>, std::span<const WebItem>&);
  friend class PropertyAdapter;
  v8::MaybeLocal<v8::Value> CallWeb(std::uint64_t, BindingOp,
               const WebArgument*, std::size_t);
  void ReturnDomValue(const v8::FunctionCallbackInfo<v8::Value>&, idl_abi::DomResult, const DomReply&);
  void ReadNode(BindingOp, const v8::FunctionCallbackInfo<v8::Value>&, std::uint64_t);

  void InvokeText(BindingOp, const v8::FunctionCallbackInfo<v8::Value>&, std::uint64_t);
  void InvokeElement(BindingOp, const v8::FunctionCallbackInfo<v8::Value>&, std::uint64_t);
  v8::Isolate* isolate_;
  const std::thread::id owner_ = std::this_thread::get_id();
  V8Runtime* host_;
  Runtime* runtime_;
  window_plan::Policy* policy_;
  ResourceDispatcher resources_;
  bool closed_ = false, release_failed_ = false;
  std::vector<std::uint64_t> closed_stats_;
  ObjectRegistry objects_{*this};
  EventRegistry events_{*this};
  ObserverRegistry observers_{*this};
  TimerRegistry timers_{*this};
  FetchRegistry fetches_{*this};
  DocumentEngine document_{*this};
  const WebHost adapter_{this, Effect, Frame, DocumentEngine::ExecuteHostAction,
                         DocumentEngine::StartDocumentFetch, DocumentEngine::Queue,
                         DocumentEngine::Cancel, OpenWindow, Mount};
  struct CallbackData {
    WebSession* session;
    v8::Global<v8::Object> object;
  };
  static void CollectData(const v8::WeakCallbackInfo<CallbackData>&);
  std::map<CallbackData*, std::unique_ptr<CallbackData>> callback_data_;
};
