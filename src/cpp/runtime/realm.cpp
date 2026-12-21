#include "runtime/realm.h"

#include <libplatform/libplatform.h>
#include <optional>
#include <stdexcept>
#include <utility>

// MSVC's equivalent of the frame address intrinsic used by this cppgc SDK.
#if defined(_MSC_VER) && !defined(__clang__)
#include <intrin.h>
#define __builtin_frame_address(level) _AddressOfReturnAddress()
#endif
#include <cppgc/cross-thread-persistent.h>
#if defined(_MSC_VER) && !defined(__clang__)
#undef __builtin_frame_address
#endif

namespace pyv8c {
Engine::Engine(std::shared_ptr<v8::Platform> platform) : platform_(std::move(platform)) {
  if (!platform_) throw std::invalid_argument("Missing V8 platform");
  allocator_.reset(v8::ArrayBuffer::Allocator::NewDefaultAllocator());
  if (!allocator_) throw std::bad_alloc();
  v8::Isolate::CreateParams params;
  params.array_buffer_allocator = allocator_.get();
  isolate_ = v8::Isolate::New(params);
  if (!isolate_) throw std::bad_alloc();
  isolate_->SetMicrotasksPolicy(v8::MicrotasksPolicy::kExplicit);
  isolate_->SetMemorySaverMode(true);
}

v8::Isolate* Engine::isolate() const {
  if (owner_ != std::this_thread::get_id()) throw std::logic_error("V8 owner thread required");
  return isolate_;
}

Engine::~Engine() {
  v8::platform::NotifyIsolateShutdown(platform_.get(), isolate());
  isolate_->Dispose();
}

struct Agent::Storage {
  explicit Storage(v8::Isolate* vm) : queue(v8::MicrotaskQueue::New(vm, v8::MicrotasksPolicy::kExplicit)) {}
  cppgc::subtle::CrossThreadPersistent<v8::MicrotaskQueue> queue;
};

Agent::Agent(Engine& engine) : engine_(engine) {
  v8::Isolate::Scope entered(isolate());
  storage_ = std::make_unique<Storage>(isolate());
}
Agent::~Agent() = default;
v8::MicrotaskQueue* Agent::queue() const { return storage_->queue.Get(); }

Realm::Realm(Agent& agent, const Installer& install) : agent_(agent) {
  auto* vm = agent_.isolate();
  v8::Isolate::Scope entered(vm);
  v8::HandleScope handles(vm);
  const auto [context, id, retire] = install(vm, agent_.queue());
  if (context.IsEmpty() || context->GetMicrotaskQueue() != agent_.queue())
    throw std::runtime_error("Realm installation failed");
  id_ = id;
  retire_ = retire;
  context_.Reset(vm, context);
}

Realm::~Realm() {
  auto* vm = agent_.isolate();
  v8::Isolate::Scope entered(vm);
  v8::HandleScope handles(vm);
  const auto ctx = context();
  if (retire_) retire_(ctx);
  ctx->DetachGlobal();
  context_.Reset();
}

v8::Local<v8::Context> Realm::context() const { return context_.Get(agent_.isolate()); }

Result Realm::Evaluate(std::string_view source, std::string_view filename) {
  return Run(source, filename, true);
}
Result Realm::Execute(std::string_view source, std::string_view filename) {
  return Run(source, filename, false);
}
Result Realm::Run(std::string_view source, std::string_view filename, bool stringify) {
  auto* vm = agent_.isolate();
  v8::Isolate::Scope entered(vm);
  v8::HandleScope handles(vm);
  const auto ctx = context();
  const bool top_level = !vm->InContext();
  v8::Context::Scope scope(ctx);
  v8::TryCatch catcher(vm);
  auto result = RunScript(ctx, source, filename, stringify);
  if (result.status == Result::Terminated) return result;
  if (top_level) agent_.queue()->PerformCheckpoint(vm);
  if (catcher.HasTerminated() || vm->IsExecutionTerminating()) return {Result::Terminated, {}};
  return result;
}

Result RunScript(v8::Local<v8::Context> ctx, std::string_view source, std::string_view filename, bool stringify) {
  auto* vm = v8::Isolate::GetCurrent();
  v8::TryCatch catcher(vm);
  if (source.size() > v8::String::kMaxLength) return {Result::Exception, "Source exceeds V8 string limit"};
  std::optional<v8::ScriptOrigin> origin;
  if (!filename.empty()) {
    if (filename.size() > v8::String::kMaxLength)
      return {Result::Exception, "Filename exceeds V8 string limit"};
    v8::Local<v8::String> name;
    if (!v8::String::NewFromUtf8(vm, filename.data(), v8::NewStringType::kNormal,
                                 static_cast<int>(filename.size())).ToLocal(&name)) {
      if (catcher.HasTerminated() || vm->IsExecutionTerminating()) return {Result::Terminated, {}};
      return {Result::Exception, "Invalid script filename"};
    }
    origin.emplace(name);
  }
  v8::Local<v8::String> text;
  v8::Local<v8::Script> script;
  v8::Local<v8::Value> value;
  const bool ok = v8::String::NewFromUtf8(vm, source.empty() ? "" : source.data(), v8::NewStringType::kNormal,
                                          static_cast<int>(source.size()))
                      .ToLocal(&text) &&
                  v8::Script::Compile(ctx, text, origin ? &*origin : nullptr).ToLocal(&script) &&
                  script->Run(ctx).ToLocal(&value) &&
                  (!stringify || value->ToString(ctx).ToLocal(&text));
  if (catcher.HasTerminated() || vm->IsExecutionTerminating()) return {Result::Terminated, {}};
  if (!ok) {
    const auto message = catcher.Message();
    text = message.IsEmpty() ? v8::String::NewFromUtf8Literal(vm, "JavaScript exception") : message->Get();
    catcher.Reset();
  }
  if (ok && !stringify) return {Result::Ok, {}};
  v8::String::Utf8Value utf8(vm, text);
  if (!*utf8) throw std::bad_alloc();
  return {ok ? Result::Ok : Result::Exception, std::string(*utf8, utf8.length())};
}
}  // namespace pyv8c
