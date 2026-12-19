#include "web/web_session.h"
#include "web/bindings/conversions.h"
#include "idl/receiver.h"
#include <algorithm>

using namespace webv8;

void TimerBinding(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  const auto& member = window_plan::CallbackMember(info);
  auto context = window_plan::ResolveReceiver(info, member.receiver);
  if (context.IsEmpty()) return;
  auto* session = WebSession::ActiveSession(context);
  if (!session) return Error(isolate, "Timer target is closed", "InvalidStateError");
  v8::Context::Scope scope(context);
  try {
    session->timers_.Bind(info, window_plan::CallbackOperation(info, member));
  } catch (const std::exception& e) {
    Error(info.GetIsolate(), e.what(), "InvalidStateError");
  }
}

void PerformanceBinding(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  const auto& member = window_plan::CallbackMember(info);
  auto context = window_plan::ResolveReceiver(info, member.receiver);
  if (context.IsEmpty()) return;
  auto* session = WebSession::ActiveSession(context);
  if (!session) return Error(isolate, "Performance target is closed", "InvalidStateError");
  v8::Context::Scope scope(context);
  try {
    session->timers_.ReadClock(info, window_plan::CallbackOperation(info, member));
  } catch (const std::exception& e) {
    Error(info.GetIsolate(), e.what(), "InvalidStateError");
  }
}

void TimerRegistry::ReadClock(const v8::FunctionCallbackInfo<v8::Value>& info, BindingOp op) {
  if (op != BindingOp::ClockNow && op != BindingOp::TimeOrigin)
    throw std::logic_error("invalid Performance adapter operation");
  TimerReply result{};
  const auto read = op == BindingOp::ClockNow ? TimerOp::Now : TimerOp::Origin;
  if (pyv8c_timer(session_.runtime_, read, session_.RealmId(), 0, &result)) return Error(session_.isolate_, "Inactive clock");
  info.GetReturnValue().Set(result.time);
}

void TimerRegistry::Detach(std::uint64_t realm) {
  std::erase_if(entries_, [realm](const auto& item) { return item.second.realm == realm; });
}

void TimerRegistry::Close() {
  if (!entries_.empty()) session_.release_failed_ = true;
  entries_.clear();
}

void TimerRegistry::Bind(const v8::FunctionCallbackInfo<v8::Value>& info, BindingOp op) {
  if (op != BindingOp::SetTimeout && op != BindingOp::SetInterval && op != BindingOp::ClearTimer)
    throw std::logic_error("invalid Timer adapter operation");
  const auto realm = session_.RealmId();
  auto context = session_.isolate_->GetCurrentContext();
  TimerReply result{};
  if (op == BindingOp::ClearTimer) {
    int id;
    if (!info[0]->Int32Value(context).To(&id)) return;
    if (pyv8c_timer(session_.runtime_, TimerOp::Cancel, realm, id, &result))
      return Error(session_.isolate_, "Timer cancellation failed");
    if (result.id) entries_.erase(result.id);
    return;
  }
  if (!info.Length()) return Error(session_.isolate_, "Timer handler required");
  auto handler = info[0];
  if (!handler->IsFunction()) {
    v8::Local<v8::String> text;
    if (!handler->ToString(context).ToLocal(&text)) return;
    handler = text;
  }
  int delay;
  if (!info[1]->Int32Value(context).To(&delay)) return;
  TimerHandles entry{realm, v8::Global<v8::Value>(session_.isolate_, handler), {}};
  for (int i = 2; i < info.Length(); ++i) entry.args.emplace_back(session_.isolate_, info[i]);
  auto start = op == BindingOp::SetTimeout ? TimerOp::Timeout : TimerOp::Interval;
  if (pyv8c_timer(session_.runtime_, start, realm, static_cast<std::uint32_t>(delay), &result))
    return Error(session_.isolate_, "Timer registration failed");
  try {
    entries_.emplace(result.id, std::move(entry));
  } catch (...) {
    TimerReply ignored{};
    if (pyv8c_timer(session_.runtime_, TimerOp::Cancel, realm, result.id, &ignored))
      session_.release_failed_ = true;
    throw;
  }
  info.GetReturnValue().Set(result.id);
}

void TimerRegistry::PostDue(std::uint64_t realm, std::uint32_t timer) {
  auto context = session_.host_->GetRealm(realm);
  if (!context.IsEmpty()) {
    v8::Context::Scope scope(context);
    auto id = v8::Integer::NewFromUnsigned(session_.isolate_, timer);
    v8::Local<v8::Function> task;
    if (v8::Function::New(context, FireTimer, id).ToLocal(&task) &&
        !session_.host_->QueueCallback(realm, task))
      return;
  }
  TimerReply ignored{};
  pyv8c_timer(session_.runtime_, TimerOp::Cancel, realm, timer, &ignored);
  entries_.erase(timer);
}

void TimerRegistry::FireTimer(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto isolate = info.GetIsolate();
  auto context = isolate->GetCurrentContext();
  auto* session = WebSession::ActiveSession(context);
  if (!session) return;
  auto id = info.Data().As<v8::Uint32>()->Value();
  auto& timers = session->timers_.entries_;
  auto it = timers.find(id);
  if (it == timers.end()) return;
  auto realm = it->second.realm;
  if (session->host_->FindRealm(context) != realm) return;
  TimerReply reply{};
  if (pyv8c_timer(session->runtime_, TimerOp::Claim, realm, id, &reply) || !reply.id) return;
  struct Finish {
    Runtime* runtime;
    std::uint64_t realm;
    std::uint32_t id;
    ~Finish() {
      TimerReply result{};
      pyv8c_timer(runtime, TimerOp::Finish, realm, id, &result);
    }
  } finish{session->runtime_, realm, id};
  // Copy local handles before entering JS: clearInterval can erase its own registration.
  auto& entry = it->second;
  auto handler = entry.handler.Get(isolate);
  std::vector<v8::Local<v8::Value>> args;
  for (auto& arg : entry.args) args.push_back(arg.Get(isolate));
  if (!reply.repeat) timers.erase(it);
  v8::TryCatch errors(isolate);
  errors.SetVerbose(true);
  v8::Local<v8::Value> ignored;
  if (handler->IsFunction()) {
    if (!session->host_
             ->Call(context, handler.As<v8::Function>(), context->Global(), static_cast<int>(args.size()),
                    args.data())
             .ToLocal(&ignored))
      ignored.Clear();
  } else {
    if (!ScriptExecutor::CompileAndRun(context, handler.As<v8::String>()).ToLocal(&ignored)) ignored.Clear();
  }
}
