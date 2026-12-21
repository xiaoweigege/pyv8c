#include "bridge/clone.h"
#include "bridge/data.h"
#include <data.h>
#include <utility>

namespace pyv8c::bridge {
namespace {
using namespace v8;

bool Invalid(Isolate* vm, const char* reason) {
  vm->ThrowException(Exception::TypeError(String::NewFromUtf8(vm, reason).ToLocalChecked()));
  return false;
}

bool CloneError(State& state, const char* reason) {
  auto* vm = state.vm;
  if (vm->IsExecutionTerminating()) return false;
  auto error = bindings_data_exception(state.session, "DataCloneError", reason);
  if (!error.handle) return Invalid(vm, reason);
  auto exception = state.Wrap(vm->GetCurrentContext(), error.brand, error.handle);
  if (!exception.IsEmpty()) vm->ThrowException(exception);
  return false;
}

// Convert sequence<object> once, before inspecting the value being cloned. A
// V8 Set both roots the iterable's results and compares by object identity.
bool Transfers(State& state, Local<Value> options, LocalVector<ArrayBuffer>& buffers) {
  if (options->IsNullOrUndefined()) return true;
  auto* vm = state.vm;
  auto ctx = vm->GetCurrentContext();
  if (!options->IsObject()) return Invalid(vm, "Expected a dictionary");
  Local<Value> transfer;
  auto field = String::NewFromUtf8Literal(vm, "transfer");
  if (!options.As<Object>()->Get(ctx, field).ToLocal(&transfer)) return false;
  if (transfer->IsUndefined()) return true;
  auto seen = Set::New(vm);
  std::size_t count = 0;
  if (!Each(ctx, transfer, [&](Local<Value> value) {
        if (!value->IsObject()) return Invalid(vm, "Expected an object in the transfer list");
        ++count;
        return !seen->Add(ctx, value).IsEmpty();
      })) return false;
  if (seen->Size() != count) return CloneError(state, "Duplicate transferable");
  auto items = seen->AsArray();
  buffers.reserve(count);
  for (Id i = 0; i < items->Length(); ++i) {
    Local<Value> item;
    if (!items->Get(ctx, i).ToLocal(&item)) return false;
    if (!item->IsArrayBuffer()) return CloneError(state, "Object is not transferable");
    buffers.push_back(item.As<ArrayBuffer>());
  }
  return true;
}

bool Validate(State& state, const LocalVector<ArrayBuffer>& buffers) {
  for (auto buffer : buffers) {
    if (buffer->WasDetached()) return CloneError(state, "ArrayBuffer is already detached");
    if (!buffer->IsDetachable() || buffer->IsImmutable())
      return Invalid(state.vm, "ArrayBuffer is not detachable");
  }
  return true;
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
    if (!Validate(state_, buffers)) return {};
    auto [data, size] = writer_.Release();
    auto free = [this](std::uint8_t* bytes) { FreeBufferMemory(bytes); };
    std::unique_ptr<std::uint8_t, decltype(free)> bytes(data, free);
    ValueDeserializer reader(state_.vm, data, size, this);
    reader_ = &reader;
    if (!reader.ReadHeader(ctx).FromMaybe(false)) return {};
    for (Id i = 0; i < buffers.size(); ++i) {
      auto target = ArrayBuffer::New(state_.vm, buffers[i]->GetBackingStore());
      reader.TransferArrayBuffer(i, target);
    }
    return reader.ReadValue(ctx);
  }

 private:
  void ThrowDataCloneError(Local<String> message) override {
    String::Utf8Value reason(state_.vm, message);
    CloneError(state_, *reason ? *reason : "Value could not be cloned");
  }

  Maybe<bool> WriteHostObject(Isolate*, Local<Object> source) override {
    // Rust decides which brands can be cloned. Acquire a snapshot here, not
    // after subsequent getters have run or the original wrapper has died.
    objects_.emplace_back();
    if (!bindings_clone_object(state_.session, state_.Unwrap(source), &objects_.back())) {
      CloneError(state_, "Native object could not be cloned");
      return Nothing<bool>();
    }
    writer_.WriteUint32(static_cast<Id>(objects_.size() - 1));
    return Just(true);
  }

  MaybeLocal<Object> ReadHostObject(Isolate* vm) override {
    Id index;
    if (!reader_->ReadUint32(&index) || index >= objects_.size() || !objects_[index].handle) {
      CloneError(state_, "Invalid native object reference");
      return {};
    }
    auto& object = objects_[index];
    return state_.Wrap(vm->GetCurrentContext(), object.brand, std::exchange(object.handle, 0));
  }

  Maybe<Id> GetSharedArrayBufferId(Isolate*, Local<SharedArrayBuffer>) override {
    CloneError(state_, "SharedArrayBuffer requires cross-origin isolation");
    return Nothing<Id>();
  }

  Maybe<Id> GetWasmModuleTransferId(Isolate*, Local<WasmModuleObject> module) override {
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

void StructuredClone(State& state, const Info& info) {
  auto* vm = state.vm;
  LocalVector<ArrayBuffer> buffers(vm);
  if (!Transfers(state, info[1], buffers) || !Validate(state, buffers)) return;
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
