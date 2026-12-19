#include "web/web_session.h"
#include "web/bindings/conversions.h"

#include <array>
#include <memory>

using namespace webv8;

namespace {
// Stack storage is an optimization, not a limit. Both arrays stay at stable
// addresses while ToString or dictionary getters re-enter the dispatcher.
using TextBuffer = std::vector<std::uint16_t>;
template<class T>
struct Scratch {
  std::array<T, 3> local{};
  std::unique_ptr<T[]> overflow;
  T* storage(unsigned count) {
    if (count <= local.size()) return local.data();
    overflow = std::make_unique<T[]>(count);
    return overflow.get();
  }
};
}  // namespace

void WebSession::InvokeElement(BindingOp op,
                               const v8::FunctionCallbackInfo<v8::Value>& info,
                               std::uint64_t id) {
  const auto route = idl_abi::Route(op);
  const auto context = isolate_->GetCurrentContext();
  using idl_abi::Param;
  if (static_cast<unsigned>(info.Length()) < route.args.required)
    return Error(isolate_, "Missing argument");
  Scratch<WebArgument> arguments;
  Scratch<TextBuffer> strings;
  const auto fixed = route.args.count;
  const bool variadic = fixed && route.args.items[fixed - 1].type == Param::VariadicStrings;
  const auto count = variadic ? static_cast<unsigned>(info.Length()) : fixed;
  auto* args = arguments.storage(count);
  auto* buffers = strings.storage(count);
  for (unsigned i = 0; i < count; ++i) {
    const auto& param = route.args.items[i < fixed ? i : fixed - 1];
    auto value = info[static_cast<int>(i)];
    auto& arg = args[i];
    switch (param.type) {
      case Param::UnsignedLong: {
        // Run JS coercion exactly once. Use V8's numeric ToUint32 path for
        // modulo conversion, including negative values returned by valueOf.
        v8::Local<v8::Number> numeric;
        std::uint32_t number;
        if (!value->ToNumber(context).ToLocal(&numeric) ||
            !numeric->Uint32Value(context).To(&number)) return;
        arg = {WebTag::UnsignedLong, number, {}};
        break;
      }
      case Param::OptionalString:
        if (value->IsUndefined()) break;
        [[fallthrough]];
      case Param::VariadicStrings:
      case Param::String: {
        v8::Local<v8::String> text;
        if (!value->ToString(context).ToLocal(&text)) return;
        buffers[i] = Text(isolate_, text);
        arg = {WebTag::String, 0, View(buffers[i])};
        break;
      }
      case Param::NullableNode:
        if (value->IsNullOrUndefined()) { arg.tag = WebTag::Null; break; }
        [[fallthrough]];
      case Param::Node:
        arg = {WebTag::Node, Unwrap(value), {}};
        if (!arg.scalar) return Error(isolate_, "Expected a Node");
        break;
      case Param::OptionalBoolean:
        if (value->IsUndefined()) break;
        [[fallthrough]];
      case Param::Boolean:
        arg = {WebTag::Boolean, value->BooleanValue(isolate_), {}};
        break;
      case Param::BooleanDictionary: {
        arg = {WebTag::Boolean, param.fallback, {}};
        if (value->IsNullOrUndefined()) break;
        if (!value->IsObject()) return Error(isolate_, "Expected a dictionary");
        v8::Local<v8::Value> member;
        if (!value.As<v8::Object>()->Get(context, String(isolate_, param.key)).ToLocal(&member)) return;
        if (!member->IsUndefined()) arg.scalar = member->BooleanValue(isolate_);
        break;
      }
    }
  }
  if (route.web) {
    v8::Local<v8::Value> result;
    if (CallWeb(id, op, args, count).ToLocal(&result)) info.GetReturnValue().Set(result);
    return;
  }

  // Internal DOM primitives and reflected attributes retain their compact ABI.
  DomRequest request{route.op, id, 0, route.flag};
  TextBuffer key;
  if (route.reflected) {
    key = Text(isolate_, String(isolate_, route.reflected));
    request.first = View(key);
  }
  if (route.args.count && args[0].tag == WebTag::Boolean) {
    request.number = args[0].scalar;
    if (route.reflected && !request.number) request.op = DomOperation::RemoveAttribute;
  } else if (route.args.count) {
    if (route.reflected) request.second = args[0].text;
    else request.first = args[0].text;
  }
  Reply reply(this, request);
  if (reply.Check()) ReturnDomValue(info, route.result, reply.value);
}
