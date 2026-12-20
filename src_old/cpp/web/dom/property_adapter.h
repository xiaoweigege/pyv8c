#pragma once
#include "binding_abi.h"
#include "v8.h"

namespace window_plan { struct NativeAdapter; }
class PropertyAdapter {
 public:
  static void Install(const window_plan::NativeAdapter&, idl_abi::Receiver, v8::Local<v8::ObjectTemplate>);
 private:
  template<class T>
  static v8::MaybeLocal<v8::Value> Read(const v8::PropertyCallbackInfo<T>&, const WebArgument*, bool names = false);
};
