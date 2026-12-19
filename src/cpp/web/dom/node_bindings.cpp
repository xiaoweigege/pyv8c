#include "web/web_session.h"
#include "web/bindings/conversions.h"

using namespace webv8;

void WebSession::ReadNode(BindingOp op, const v8::FunctionCallbackInfo<v8::Value>& info, std::uint64_t id) {
  const auto route = idl_abi::Route(op);
  Reply reply(this, {route.op, id, 0, route.flag});
  if (reply.Check()) ReturnDomValue(info, route.result, reply.value);
}

void WebSession::ReturnDomValue(const v8::FunctionCallbackInfo<v8::Value>& info,
                                idl_abi::DomResult kind, const DomReply& value) {
  using Result = idl_abi::DomResult;
  auto out = info.GetReturnValue();
  switch (kind) {
    case Result::Node:
      if (value.node) out.Set(Wrap(value.node));
      else out.SetNull();
      break;
    case Result::NullableString:
      if (!value.number) return out.SetNull();
      [[fallthrough]];
    case Result::String: return out.Set(String(isolate_, value.text, value.text_len));
    case Result::Integer: return out.Set(static_cast<int>(value.number));
    case Result::Boolean: return out.Set(value.number != 0);
    case Result::Void: break;
  }
}

void WebSession::InvokeText(BindingOp op, const v8::FunctionCallbackInfo<v8::Value>& info, std::uint64_t id) {
  switch (op) {
    case BindingOp::SetScriptText: {
      v8::Local<v8::String> text;
      if (!info[0]->ToString(isolate_->GetCurrentContext()).ToLocal(&text)) return;
      auto chars = Text(isolate_, text);
      DomRequest request{DomOperation::SetScriptText, id};
      request.first = View(chars);
      Reply result(this, request);
      result.Check();
      return;
    }
    case BindingOp::TextContent: {
      Reply value(this, {DomOperation::TextContent, id});
      if (!value.Check()) return;
      if (value.value.number) return info.GetReturnValue().SetNull();
      return info.GetReturnValue().Set(String(isolate_, value.value.text, value.value.text_len));
    }
    default:
      throw std::logic_error("invalid text adapter");
  }
}
