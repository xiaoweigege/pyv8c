#include "web/web_session.h"
#include "idl/window_context.h"
#include "web/bindings/conversions.h"

using namespace webv8;

void WebSession::InvokeDocument(BindingOp op, const v8::FunctionCallbackInfo<v8::Value>& info,
                                std::uint64_t id) {
  switch (op) {
    case BindingOp::DocumentUrl:
    case BindingOp::ReadyState: {
      auto property = op == BindingOp::DocumentUrl ? DomOperation::DocumentUrl : DomOperation::ReadyState;
      Reply state(this, {property, id});
      if (!state.Check()) return;
      return info.GetReturnValue().Set(String(isolate_, state.value.text, state.value.text_len));
    }
    case BindingOp::CurrentScript: {
      Reply value(this, {DomOperation::CurrentScript, id});
      if (!value.Check()) return;
      if (!value.value.node) return info.GetReturnValue().SetNull();
      return info.GetReturnValue().Set(Wrap(value.value.node));
    }
    case BindingOp::DefaultView: {
      auto context = isolate_->GetCurrentContext();
      if (context->GetEmbedderData(window_plan::ContextSlotIndex(window_plan::ContextSlot::Document)) ==
              info.This() &&
          !context->GetEmbedderData(window_plan::ContextSlotIndex(window_plan::ContextSlot::Parent))
               ->IsNull() &&
          host_->FindRealm(context))
        info.GetReturnValue().Set(context->Global());
      else
        info.GetReturnValue().SetNull();
      return;
    }
    default:
      throw std::logic_error("invalid document adapter");
  }
}

void WebSession::InvokeFrame(BindingOp op, const v8::FunctionCallbackInfo<v8::Value>& info,
                             std::uint64_t id) {
  switch (op) {
    case BindingOp::ContentWindow:
    case BindingOp::ContentDocument: {
      Navigation frame(this, {NavigationOp::Lookup, 0, 0, id});
      if (!frame.realm) return info.GetReturnValue().SetNull();
      auto context = host_->GetRealm(frame.realm);
      if (context.IsEmpty()) return info.GetReturnValue().SetNull();
      if (op == BindingOp::ContentWindow) return info.GetReturnValue().Set(context->Global());
      if (!frame.same_origin) return info.GetReturnValue().SetNull();
      return info.GetReturnValue().Set(
          context->GetEmbedderData(window_plan::ContextSlotIndex(window_plan::ContextSlot::Document)));
    }
    default:
      throw std::logic_error("invalid frame adapter");
  }
}
