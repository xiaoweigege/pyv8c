#include "web/web_session.h"
#include <bit>
#include <limits>

// Rust owns the preorder stream and UTF-16 buffers for the duration of the
// sink. Never run setters or consult replaceable JS constructors here.
v8::MaybeLocal<v8::Value> WebSession::ReadWebValue(v8::Local<v8::Context> context,
                                                   std::span<const WebItem>& items) {
  if (items.empty()) return {};
  const auto& item = items.front();
  items = items.subspan(1);
  if (item.count > static_cast<unsigned>(std::numeric_limits<int>::max())) return {};
  switch (item.tag) {
    case ResultTag::Undefined: return v8::Undefined(isolate_);
    case ResultTag::Null: return v8::Null(isolate_);
    case ResultTag::Boolean: return v8::Boolean::New(isolate_, item.bits != 0);
    case ResultTag::Number: return v8::Number::New(isolate_, std::bit_cast<double>(item.bits));
    case ResultTag::Native: return objects_.Wrap(item.bits, ObjectRegistry::Kind::Native);
    case ResultTag::Node: return Wrap(item.bits);
    case ResultTag::String: {
      if (!item.count) return v8::String::Empty(isolate_);
      v8::Local<v8::String> text;
      if (!item.text || !v8::String::NewFromTwoByte(isolate_, item.text, v8::NewStringType::kNormal,
                                                    static_cast<int>(item.count)).ToLocal(&text)) return {};
      return text;
    }
    case ResultTag::Array: {
      if (item.count > items.size()) return {};
      auto array = v8::Array::New(isolate_, static_cast<int>(item.count));
      for (std::uint32_t i = 0; i < item.count; ++i) {
        v8::HandleScope scope(isolate_);
        v8::Local<v8::Value> value;
        if (!ReadWebValue(context, items).ToLocal(&value) ||
            !array->CreateDataProperty(context, i, value).FromMaybe(false)) return {};
      }
      return array;
    }
    case ResultTag::Object: {
      if (item.count > items.size() / 2) return {};
      auto object = v8::Object::New(isolate_);
      for (std::uint32_t i = 0; i < item.count; ++i) {
        v8::HandleScope scope(isolate_);
        v8::Local<v8::Value> key, value;
        if (items.empty() || items.front().tag != ResultTag::String ||
            !ReadWebValue(context, items).ToLocal(&key) || !ReadWebValue(context, items).ToLocal(&value) ||
            !object->CreateDataProperty(context, key.As<v8::String>(), value).FromMaybe(false)) return {};
      }
      return object;
    }
  }
  return {};
}

v8::MaybeLocal<v8::Value> WebSession::CallWeb(std::uint64_t target,
                         BindingOp op, const WebArgument* args, std::size_t count) {
  struct Sink {
    WebSession* session;
    v8::Local<v8::Value> result;
  } sink{this, {}};
  auto accept = [](void* data, const WebItem* stream, std::size_t size) noexcept -> std::int32_t {
    auto& out = *static_cast<Sink*>(data);
    try {
      auto context = out.session->isolate_->GetCurrentContext();
      std::span<const WebItem> items(stream, size);
      if (out.session->ReadWebValue(context, items).ToLocal(&out.result) && items.empty()) return 0;
      return static_cast<int>(RuntimeStatus::InvalidArgument);
    } catch (...) {
      return static_cast<int>(RuntimeStatus::Panic);
    }
  };
  int status;
  {
    v8::TryCatch errors(isolate_);
    status = pyv8c_web_call(runtime_, target, static_cast<std::uint32_t>(op), args, count,
                            &sink, accept, &adapter_);
    if (errors.HasCaught()) {
      if (!errors.HasTerminated()) errors.ReThrow();
      return {};
    }
  }
  if (!CheckDomStatus(status)) return {};
  return sink.result;
}
