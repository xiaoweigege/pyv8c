#include "bridge/clone.h"
#include "bridge/data.h"
#include <data.h>
#include <string_view>
#include <utility>

namespace pyv8c::bridge {
namespace {
using namespace v8;

// Only V8 can inspect identity and backing stores. The Rust policy selects
// the permitted phase and exception; no borrow is held while JS executes.
bool Step(State& state, CloneStage stage, Id facts = 0, std::string_view reason = {}) {
  auto* vm = state.vm;
  if (vm->IsExecutionTerminating()) return false;
  DataResult result;
  if (!bindings_clone_step(state.session, stage, facts, reason.data(), reason.size(), &result)) {
    vm->ThrowException(Exception::Error(String::NewFromUtf8Literal(vm, "Clone policy failed")));
    return false;
  }
  if (result.kind == DataReply::Undefined) return true;
  if (result.kind == DataReply::Throw) {
    auto error = state.Wrap(vm->GetCurrentContext(), result.brand, result.handle);
    if (!error.IsEmpty()) vm->ThrowException(error);
  } else {
    Local<String> message;
    if (String::NewFromUtf8(vm, static_cast<const char*>(result.data), NewStringType::kNormal,
                            static_cast<int>(result.size)).ToLocal(&message))
      vm->ThrowException(Exception::TypeError(message));
  }
  return false;
}

Id BufferFacts(const LocalVector<ArrayBuffer>& buffers) {
  Id facts = 0;
  for (auto buffer : buffers) {
    if (buffer->WasDetached()) facts |= TransferFact::Detached;
    if (!buffer->IsDetachable() || buffer->IsImmutable()) facts |= TransferFact::NotDetachable;
  }
  return facts;
}

bool Prepare(State& state, const LocalVector<Value>& transfer, LocalVector<ArrayBuffer>& buffers) {
  auto ctx = state.vm->GetCurrentContext();
  auto seen = Set::New(state.vm);
  Id facts = 0;
  buffers.reserve(transfer.size());
  for (auto item : transfer) {
    if (seen->Add(ctx, item).IsEmpty()) return false;
    if (item->IsArrayBuffer()) buffers.push_back(item.As<ArrayBuffer>());
    else facts |= TransferFact::Other;
  }
  if (seen->Size() != transfer.size()) facts |= TransferFact::Duplicate;
  return Step(state, CloneStage::Prepare, facts | BufferFacts(buffers));
}

// The two V8 delegates and the native snapshots belong to this call only.
// Nested structuredClone calls from getters have independent transfer lists.
class Message final : public ValueSerializer::Delegate, public ValueDeserializer::Delegate {
 public:
  explicit Message(State& state) : state_(state), writer_(state.vm, this) {}
  ~Message() override {
    for (auto object : objects_)
      if (object.handle) bindings_release(state_.session, object.handle);
  }

  MaybeLocal<Value> Copy(Local<Context> ctx, Local<Value> source, const LocalVector<ArrayBuffer>& buffers) {
    for (Id i = 0; i < buffers.size(); ++i) writer_.TransferArrayBuffer(i, buffers[i]);
    writer_.WriteHeader();
    if (!writer_.WriteValue(ctx, source).FromMaybe(false)) return {};
    // Getters may detach a listed buffer, even one absent from the payload.
    if (!buffers.empty() && !Step(state_, CloneStage::Serialized, BufferFacts(buffers))) return {};
    auto [data, size] = writer_.Release();
    auto free = [this](std::uint8_t* bytes) { FreeBufferMemory(bytes); };
    std::unique_ptr<std::uint8_t, decltype(free)> bytes(data, free);
    ValueDeserializer reader(state_.vm, data, size, this);
    if (!reader.ReadHeader(ctx).FromMaybe(false)) return {};
    for (Id i = 0; i < buffers.size(); ++i) {
      auto target = ArrayBuffer::New(state_.vm, buffers[i]->GetBackingStore());
      reader.TransferArrayBuffer(i, target);
    }
    reader_ = &reader;  // ReadHostObject runs synchronously inside ReadValue.
    auto result = reader.ReadValue(ctx);
    reader_ = nullptr;
    return result;
  }

 private:
  void ThrowDataCloneError(Local<String> message) override {
    String::Utf8Value reason(state_.vm, message);
    Step(state_, CloneStage::Failed, 0, *reason ? std::string_view(*reason, reason.length())
                                               : std::string_view{});
  }

  Maybe<bool> WriteHostObject(Isolate*, Local<Object> source) override {
    // Rust decides which brands can be cloned. Acquire a snapshot here, not
    // after subsequent getters have run or the original wrapper has died.
    objects_.emplace_back();
    if (!bindings_clone_object(state_.session, state_.Unwrap(source), &objects_.back())) {
      Step(state_, CloneStage::Failed, 0, "Native object could not be cloned");
      return Nothing<bool>();
    }
    writer_.WriteUint32(static_cast<Id>(objects_.size() - 1));
    return Just(true);
  }

  MaybeLocal<Object> ReadHostObject(Isolate* vm) override {
    Id index;
    if (!reader_->ReadUint32(&index) || index >= objects_.size() || !objects_[index].handle) {
      Step(state_, CloneStage::Failed, 0, "Invalid native object reference");
      return {};
    }
    auto& object = objects_[index];
    return state_.Wrap(vm->GetCurrentContext(), object.brand, std::exchange(object.handle, 0));
  }

  Maybe<Id> GetSharedArrayBufferId(Isolate*, Local<SharedArrayBuffer>) override {
    Step(state_, CloneStage::Shared);
    return Nothing<Id>();
  }

  Maybe<Id> GetWasmModuleTransferId(Isolate*, Local<WasmModuleObject> module) override {
    if (!Step(state_, CloneStage::Wasm)) return Nothing<Id>();
    modules_.push_back(module->GetCompiledModule());
    return Just(static_cast<Id>(modules_.size() - 1));
  }

  MaybeLocal<WasmModuleObject> GetWasmModuleFromId(Isolate* vm, Id index) override {
    if (index >= modules_.size()) return {};
    return WasmModuleObject::FromCompiledModule(vm, modules_[index]);
  }

  State& state_;
  ValueSerializer writer_;
  ValueDeserializer* reader_ = nullptr;
  std::vector<DataObject> objects_;
  std::vector<CompiledWasmModule> modules_;
};
}  // namespace

void StructuredClone(State& state, const Info& info, const LocalVector<Value>& transfer) {
  auto* vm = state.vm;
  LocalVector<ArrayBuffer> buffers(vm);
  if (!transfer.empty() && !Prepare(state, transfer, buffers)) return;
  Local<Value> copy;
  Message message(state);
  if (!message.Copy(vm->GetCurrentContext(), info[0], buffers).ToLocal(&copy)) return;
  // No user code between validation and commit. The runtime never installs
  // detach keys on ordinary JS ArrayBuffers.
  if (vm->IsExecutionTerminating()) return;
  for (auto buffer : buffers)
    if (!buffer->Detach({}).FromMaybe(false)) return;
  info.GetReturnValue().Set(copy);
}
}  // namespace pyv8c::bridge
