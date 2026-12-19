#include "idl/receiver.h"
#include "idl/policy.h"
#include "idl/window_context.h"
#include "idl/plan_view.h"
#include "web/bindings/conversions.h"
#include <stdexcept>

namespace window_plan {
using namespace webv8;
void Unsupported(const Call& info) {
  auto* isolate = info.GetIsolate();
  auto context = isolate->GetCurrentContext();
  auto error = v8::Exception::Error(String(isolate, "IDL member is not implemented"));
  if (!error.As<v8::Object>()->CreateDataProperty(context, String(isolate, "name"),
      String(isolate, "NotSupportedError")).FromMaybe(false)) return;
  isolate->ThrowException(error);
}


void Policy::Attach(v8::Local<v8::Context> context, v8::Isolate* isolate, bool child) {
  v8::Context::Scope scope(context);
  auto values = v8::Object::New(isolate);
  auto install = [&](int id, const std::string& json) {
    v8::Local<v8::Value> value;
    if (!v8::JSON::Parse(context, String(isolate, json.c_str())).ToLocal(&value) ||
        (value->IsArray() && !value.As<v8::Array>()->SetIntegrityLevel(context, v8::IntegrityLevel::kFrozen).FromMaybe(false)) ||
        !values->CreateDataProperty(context, id, value).FromMaybe(false))
      throw std::runtime_error("cannot materialize IDL value");
  };
  for (const auto& [id, entry] : entries)
    if (!entry.callback) install(id, child && !entry.frame_json.empty() ? entry.frame_json : entry.json);
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Fixed), values);
  context->SetEmbedderData(ContextSlotIndex(ContextSlot::Policy), v8::External::New(isolate, this, v8::kExternalPointerTypeTagDefault));
}

extern "C" void pyv8c_record_miss(void*, int) noexcept;

static void InvokeExtension(const Call& info, HostExtension callback, void* data) {
  auto isolate = info.GetIsolate();
  auto context = isolate->GetCurrentContext();
  auto fail = [&](const char *message) {
    isolate->ThrowException(v8::Exception::Error(
        v8::String::NewFromUtf8(isolate, message).ToLocalChecked()));
  };
  auto args = v8::Array::New(isolate, info.Length());
  for (int i = 0; i < info.Length(); ++i)
    if (!args->CreateDataProperty(context, i, info[i]).FromMaybe(false))
      return;
  v8::Local<v8::String> json;
  if (!v8::JSON::Stringify(context, args).ToLocal(&json))
    return;
  v8::String::Utf8Value bytes(isolate, json);
  if (!*bytes) {
    fail("extension arguments could not be encoded");
    return;
  }
  ExtensionResult output{};
  const auto status = callback(data, *bytes, bytes.length(), &output);
  struct Release {
    ExtensionResult& value;
    ~Release() { if (value.release && value.data) value.release(value.data, value.size); }
  } release{output};
  if (status || output.size > 1024 * 1024 || (output.size && !output.data)) {
    if (status && output.data && output.size <= 1024 * 1024)
      isolate->ThrowException(v8::Exception::Error(v8::String::NewFromUtf8(
          isolate, output.data, v8::NewStringType::kNormal, static_cast<int>(output.size)).ToLocalChecked()));
    else fail("Python extension failed");
    return;
  }
  v8::Local<v8::String> encoded;
  v8::Local<v8::Value> value;
  if (!v8::String::NewFromUtf8(isolate, output.data,
                               v8::NewStringType::kNormal,
                               static_cast<int>(output.size))
           .ToLocal(&encoded) ||
      !v8::JSON::Parse(context, encoded).ToLocal(&value))
    return;
  info.GetReturnValue().Set(value);
}

void MemberCall(const Call& info) {
  auto isolate = info.GetIsolate();
  int id = info.Data().As<v8::Int32>()->Value();
  auto context = id < 0 ? isolate->GetCurrentContext() : ResolveReceiver(info, CallbackMember(info).receiver);
  if (context.IsEmpty()) return;
  v8::Context::Scope scope(context);
  auto state = context->GetEmbedderData(ContextSlotIndex(ContextSlot::Policy));
  if (!state->IsExternal()) return Unsupported(info);
  auto policy = static_cast<Policy*>(state.As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault));
  try {
    auto found = policy->entries.find(id);
    if (found == policy->entries.end()) {
      if (policy->diagnostics) pyv8c_record_miss(policy->diagnostics, id);
      return Unsupported(info);
    }
    if (found->second.callback) {
      const auto& entry = found->second;
      InvokeExtension(info, entry.callback, entry.data);
      if (id % 2) info.GetReturnValue().SetUndefined();
      return;
    }
    v8::Local<v8::Value> value;
    if (context->GetEmbedderData(ContextSlotIndex(ContextSlot::Fixed)).As<v8::Object>()->Get(context, id).ToLocal(&value))
      info.GetReturnValue().Set(value);
  } catch (...) {
    Error(isolate, "IDL dispatch failed", "Error");
  }
}

void PromiseCall(const Call& info) {
  PromiseResult(info, [&] { MemberCall(info); });
}
}
