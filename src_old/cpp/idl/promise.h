#pragma once
#include "v8.h"

namespace webv8 {
// A local resolver never escapes a handle scope. Only deferred jobs retain it.
struct Promise {
  v8::Local<v8::Context> context;
  v8::Local<v8::Promise::Resolver> resolver;
  bool Create(const v8::FunctionCallbackInfo<v8::Value>& info) {
    context = info.GetIsolate()->GetCurrentContext();
    if (!v8::Promise::Resolver::New(context).ToLocal(&resolver)) return false;
    info.GetReturnValue().Set(resolver->GetPromise());
    return true;
  }
  void Settle(v8::Local<v8::Value> value, bool reject) const {
    if (reject) resolver->Reject(context, value).FromMaybe(false);
    else resolver->Resolve(context, value).FromMaybe(false);
  }
};

class PendingPromise {
 public:
  void Retain(v8::Isolate* isolate, Promise promise) {
    context_.Reset(isolate, promise.context);
    resolver_.Reset(isolate, promise.resolver);
  }
  v8::Local<v8::Context> Context(v8::Isolate* isolate) const { return context_.Get(isolate); }
  // Remove both roots before Resolve can re-enter JS through a then getter.
  Promise Take(v8::Isolate* isolate) {
    Promise promise{Context(isolate), resolver_.Get(isolate)};
    context_.Reset();
    resolver_.Reset();
    return promise;
  }
 private:
  v8::Global<v8::Context> context_;
  v8::Global<v8::Promise::Resolver> resolver_;
};

// Translate synchronous conversion errors to rejection, preserving termination.
template<class Read>
void PromiseResult(const v8::FunctionCallbackInfo<v8::Value>& info, Read read) {
  auto isolate = info.GetIsolate();
  Promise promise;
  if (!promise.Create(info)) return;
  info.GetReturnValue().SetUndefined();
  v8::Local<v8::Value> error, value;
  {
    v8::TryCatch caught(isolate);
    read();
    if (caught.HasTerminated()) return;
    if (caught.HasCaught()) error = caught.Exception();
    else value = info.GetReturnValue().Get();
  }
  promise.Settle(error.IsEmpty() ? value : error, !error.IsEmpty());
  info.GetReturnValue().Set(promise.resolver->GetPromise());
}
}
