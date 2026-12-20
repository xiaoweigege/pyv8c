#pragma once
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>
#include "v8.h"
#include "dom_abi.h"
namespace webv8 {
inline constexpr v8::EmbedderDataTypeTag kWebSessionTag = 3;
inline v8::Local<v8::String> String(v8::Isolate* isolate, const char* text) {
  return v8::String::NewFromUtf8(isolate,text).ToLocalChecked();
}
inline v8::Local<v8::String> String(v8::Isolate* isolate,const std::uint16_t* data,std::size_t length) {
  if (!length) return v8::String::Empty(isolate);
  return v8::String::NewFromTwoByte(isolate,data,v8::NewStringType::kNormal,static_cast<int>(length)).ToLocalChecked();
}
inline void Error(v8::Isolate* isolate,const char* message,const char* name="TypeError") {
  auto text=String(isolate,message);
  std::string_view kind(name);
  if (kind == "TypeError") { isolate->ThrowException(v8::Exception::TypeError(text)); return; }
  if (kind == "RangeError") { isolate->ThrowException(v8::Exception::RangeError(text)); return; }
  auto error = v8::Exception::Error(text);
  if (error.As<v8::Object>()->CreateDataProperty(isolate->GetCurrentContext(),
          String(isolate, "name"), String(isolate, name)).FromMaybe(false))
    isolate->ThrowException(error);
}
template<class Table, class T>
inline bool Enum(v8::Isolate* isolate, v8::Local<v8::Context> context, v8::Local<v8::Value> value,
                 const Table& table, T& out) {
  v8::Local<v8::String> text;
  if (!value->ToString(context).ToLocal(&text)) return false;
  for (const auto& item : table) {
    if (text->StrictEquals(String(isolate, item.name))) {
      out = item.value;
      return true;
    }
  }
  Error(isolate, "Invalid enum value");
  return false;
}
inline std::vector<std::uint16_t> Text(v8::Isolate* isolate,v8::Local<v8::String> value) {
  v8::String::Value utf16(isolate,value);
  if (!utf16.length()) return {};
  return {*utf16,*utf16+utf16.length()};
}
inline DomText View(const std::vector<std::uint16_t>& value) { return {value.data(),value.size()}; }
// Consume iterables in order, including conversion before requesting the next item.
inline bool StringSequence(v8::Isolate* isolate, v8::Local<v8::Context> context, v8::Local<v8::Value> source,
                           std::vector<std::vector<std::uint16_t>>& out) {
  using namespace v8;
  auto invalid = [&]() { Error(isolate, "Expected an iterable sequence"); return false; };
  if (!source->IsObject()) return invalid();
  Local<Value> method, iterator, next;
  if (!source.As<Object>()->Get(context, Symbol::GetIterator(isolate)).ToLocal(&method)) return false;
  if (!method->IsFunction()) return invalid();
  if (!method.As<Function>()->Call(context, source, 0, nullptr).ToLocal(&iterator)) return false;
  if (!iterator->IsObject()) return invalid();
  auto object = iterator.As<Object>();
  if (!object->Get(context, String(isolate, "next")).ToLocal(&next)) return false;
  if (!next->IsFunction()) return invalid();
  for (;;) {
    HandleScope scope(isolate);
    Local<Value> step, done, item;
    if (!next.As<Function>()->Call(context, iterator, 0, nullptr).ToLocal(&step)) return false;
    if (!step->IsObject()) return invalid();
    if (!step.As<Object>()->Get(context, String(isolate, "done")).ToLocal(&done)) return false;
    if (done->BooleanValue(isolate)) return true;
    if (!step.As<Object>()->Get(context, String(isolate, "value")).ToLocal(&item)) return false;
    Local<v8::String> text;
    if (!item->ToString(context).ToLocal(&text)) return false;
    out.push_back(Text(isolate, text));
  }
}
inline void Put(v8::Isolate* isolate,v8::Local<v8::Object> object,const char* name,v8::Local<v8::Value> value) {
  object->CreateDataProperty(isolate->GetCurrentContext(),String(isolate,name),value).Check();
}
}
