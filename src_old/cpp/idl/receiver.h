#pragma once
#include "v8.h"
#include "idl/plan_view.h"

namespace window_plan {
using ReceiverCall = v8::FunctionCallbackInfo<v8::Value>;
// Non-native callbacks carry the same member/setter index as Policy.
const Member& CallbackMember(const ReceiverCall&);
BindingOp CallbackOperation(const ReceiverCall&, const Member&);
v8::Local<v8::Context> ResolveReceiver(const ReceiverCall&, Receiver);
}
