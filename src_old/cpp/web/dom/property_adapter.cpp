#include "web/dom/property_adapter.h"
#include <type_traits>
#include "web/web_session.h"
#include "idl/installer.h"
#include "web/bindings/conversions.h"

using namespace v8;

template<class T>
MaybeLocal<Value> PropertyAdapter::Read(const PropertyCallbackInfo<T>& info, const WebArgument* arg, bool names) {
  auto isolate = info.GetIsolate();
  Local<Context> context;
  if (!info.Holder()->GetCreationContext(isolate).ToLocal(&context)) return {};
  if (!context->GetSecurityToken()->StrictEquals(isolate->GetCurrentContext()->GetSecurityToken())) {
    webv8::Error(isolate, "Blocked cross-origin property access", "SecurityError");
    return {};
  }
  Context::Scope scope(context);
  // Retained wrappers outlive active Window slots. The same revocable token
  // as ordinary IDL methods also covers detached, same-agent Realms.
  auto data = info.Data().As<Object>();
  auto* session = static_cast<WebSession*>(data->GetAlignedPointerFromInternalField(0, webv8::kWebSessionTag));
  if (!session || session->closed_ || !session->host_->CanRunCallback(context)) {
    webv8::Error(isolate, "Inactive native receiver", "InvalidStateError");
    return {};
  }
  const auto id = session->objects_.Unwrap(info.Holder(), false);
  if (!id) return {};
  auto routes = idl_abi::Properties(static_cast<idl_abi::Receiver>(data->GetInternalField(2).As<Int32>()->Value()));
  auto op = names ? routes.names : !arg ? routes.length : arg->tag == WebTag::String ? routes.name : routes.index;
  return session->CallWeb(id, op, arg, arg ? 1 : 0);
}

void PropertyAdapter::Install(const window_plan::NativeAdapter& adapter, idl_abi::Receiver receiver, Local<ObjectTemplate> instance) {
  const auto routes = idl_abi::Properties(receiver);
  if (!static_cast<unsigned>(routes.index)) return;
  auto data = adapter.Data(routes.index).As<Object>();
  data->SetInternalField(2, Integer::New(Isolate::GetCurrent(), static_cast<int>(receiver)));
  auto get = [](uint32_t index, const PropertyCallbackInfo<Value>& info) {
    WebArgument arg{WebTag::UnsignedLong, index, {}};
    Local<Value> result;
    if (!Read(info, &arg).ToLocal(&result)) return Intercepted::kYes;
    if (result->IsNull()) return Intercepted::kNo;
    info.GetReturnValue().Set(result);
    return Intercepted::kYes;
  };
  auto query = [](uint32_t index, const PropertyCallbackInfo<Integer>& info) {
    Local<Value> length;
    if (!Read(info, nullptr).ToLocal(&length)) return Intercepted::kYes;
    if (index >= length.As<Uint32>()->Value()) return Intercepted::kNo;
    info.GetReturnValue().Set(static_cast<int>(ReadOnly));
    return Intercepted::kYes;
  };
  auto enumerate = [](const PropertyCallbackInfo<Array>& info) {
    Local<Value> length;
    if (!Read(info, nullptr).ToLocal(&length)) return;
    auto isolate = info.GetIsolate();
    auto count = length.As<Int32>()->Value();
    auto keys = Array::New(isolate, count);
    for (int i = 0; i < count; ++i) {
      if (!keys->CreateDataProperty(isolate->GetCurrentContext(), i, Integer::New(isolate, i)).FromMaybe(false)) return;
    }
    info.GetReturnValue().Set(keys);
  };
  auto reject = [](uint32_t, Local<Value>, const PropertyCallbackInfo<Boolean>& info) {
    if (info.ShouldThrowOnError()) webv8::Error(info.GetIsolate(), "Read-only indexed property");
    info.GetReturnValue().Set(false);
    return Intercepted::kYes;
  };
  instance->SetHandler(IndexedPropertyHandlerConfiguration(get, reject, query, nullptr, enumerate, data));
  if (!static_cast<unsigned>(routes.name)) return;
  auto named = []<class T>(Local<Name> key, const PropertyCallbackInfo<T>& info) {
    auto text = webv8::Text(info.GetIsolate(), key.As<String>());
    WebArgument arg{WebTag::String, 0, webv8::View(text)};
    Local<Value> result;
    if (!Read(info, &arg).ToLocal(&result)) return Intercepted::kYes;
    if (result->IsNull()) return Intercepted::kNo;
    if constexpr (std::is_same_v<T, Integer>)
      info.GetReturnValue().Set(static_cast<int>(ReadOnly | DontEnum));
    else
      info.GetReturnValue().Set(result);
    return Intercepted::kYes;
  };
  auto names = [](const PropertyCallbackInfo<Array>& info) {
    Local<Value> keys;
    if (Read(info, nullptr, true).ToLocal(&keys)) info.GetReturnValue().Set(keys.As<Array>());
  };
  constexpr auto flags = static_cast<PropertyHandlerFlags>(static_cast<int>(PropertyHandlerFlags::kOnlyInterceptStrings) |
                                                          static_cast<int>(PropertyHandlerFlags::kNonMasking));
  instance->SetHandler(NamedPropertyHandlerConfiguration(named, nullptr, named, nullptr, names, data, flags));
}
