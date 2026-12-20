#include "web/web_session.h"
#include "web/bindings/dictionary.h"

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
      case Param::NullToEmptyString:
        if (value->IsNull()) { arg = {WebTag::String, 0, {}}; break; }
        [[fallthrough]];
      case Param::String:
      case Param::VariadicStrings:
      case Param::OptionalString:
      {
        if (param.type == Param::OptionalString && value->IsUndefined()) break;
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
        const idl_abi::Field field[] = {{param.key, idl_abi::Conversion::Boolean, 1, 2}};
        Dictionary<> options;
        if (!options.Read(context, value, field)) return;
        arg = {WebTag::Boolean, options.flags & 2 ? options.flags & 1 : param.fallback, {}};
        break;
      }
    }
  }
  v8::Local<v8::Value> result;
  if (CallWeb(id, op, args, count).ToLocal(&result)) info.GetReturnValue().Set(result);
}
