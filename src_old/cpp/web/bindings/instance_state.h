#pragma once
#include <v8.h>

namespace webv8 {
// Private backing stores pin Rust allocations across Realm retirement. The
// deleter may run off owner; it must not touch Runtime or any V8 handles.
template<class T, void (*Drop)(T*)>
struct InstanceState {
  static v8::Local<v8::ArrayBuffer> Own(v8::Isolate* isolate, T* state) {
    auto release = [](void* ptr, std::size_t, void*) { Drop(static_cast<T*>(ptr)); };
    auto storage = v8::ArrayBuffer::NewBackingStore(state, 1, release, nullptr);
    return v8::ArrayBuffer::New(isolate, std::move(storage));
  }
  static T* Read(v8::Local<v8::Value> value) {
    return value->IsArrayBuffer() ? static_cast<T*>(value.As<v8::ArrayBuffer>()->Data()) : nullptr;
  }
};
}
