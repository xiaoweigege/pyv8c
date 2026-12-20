#pragma once
#include "binding_abi.h"
#include "web/bindings/conversions.h"
#include <span>

namespace webv8 {
// Conversion completes before the next getter. Views are local to this V8 call.
template<class EnumType = int>
struct Dictionary {
  std::uint64_t flags = 0;
  std::vector<std::vector<std::uint16_t>> strings;
  v8::Local<v8::Object> object;
  v8::Local<v8::String> text;
  EnumType enumeration{};

  bool Read(v8::Local<v8::Context> context, v8::Local<v8::Value> source,
            std::span<const idl_abi::Field> fields,
            std::span<const idl_abi::EnumValue<EnumType>> choices = {}) {
    using Kind = idl_abi::Conversion;
    auto isolate = v8::Isolate::GetCurrent();
    if (source->IsNullOrUndefined()) return true;
    if (!source->IsObject()) {
      Error(isolate, "Expected a dictionary");
      return false;
    }
    for (auto [key, type, bit, present] : fields) {
      v8::Local<v8::Value> value;
      if (!source.As<v8::Object>()->Get(context, String(isolate, key)).ToLocal(&value)) return false;
      if (value->IsUndefined()) continue;
      flags |= present;
      switch (type) {
        case Kind::Boolean:
          if (value->BooleanValue(isolate)) flags |= bit;
          break;
        case Kind::Strings:
          if (!StringSequence(isolate, context, value, strings)) return false;
          break;
        case Kind::Enumeration:
          if (!Enum(isolate, context, value, choices, enumeration)) return false;
          break;
        case Kind::String:
          if (!value->ToString(context).ToLocal(&text)) return false;
          break;
        case Kind::NullableObject:
          if (value->IsNull()) break;
          if (!value->IsObject() || value->IsProxy()) {
            Error(isolate, "Expected an object or null");
            return false;
          }
          object = value.As<v8::Object>();
          break;
        case Kind::Unsupported: break;
      }
    }
    return true;
  }
};
}
