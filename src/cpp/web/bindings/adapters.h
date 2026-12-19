#pragma once
#include "v8.h"

// Context templates can be installed before a WebSession exists.
void EventBinding(const v8::FunctionCallbackInfo<v8::Value>&);
bool DispatchRejection(v8::Local<v8::Context>, v8::Local<v8::Promise>, bool handled);

void TimerBinding(const v8::FunctionCallbackInfo<v8::Value>&);
void PerformanceBinding(const v8::FunctionCallbackInfo<v8::Value>&);
void ResourceBinding(const v8::FunctionCallbackInfo<v8::Value>&);
