#include "bridge/data.h"
#include <bit>
#include <limits>

namespace pyv8c::bridge {
namespace {
using namespace v8;
using Consume = std::function<bool(Local<Value>)>;

Local<String> Key(Isolate* vm, const char* key) {
  return String::NewFromUtf8(vm, key, NewStringType::kInternalized).ToLocalChecked();
}

bool Invalid(Isolate* vm, const char* reason) {
  vm->ThrowException(Exception::TypeError(Key(vm, reason)));
  return false;
}

bool Iterate(Local<Context> ctx, Local<Value> value, Local<Value> method, const Consume& consume) {
  auto* vm = Isolate::GetCurrent();
  if (!method->IsFunction()) return Invalid(vm, "Expected an iterable");
  Local<Value> iterator, next;
  if (!method.As<Function>()->Call(ctx, value, 0, nullptr).ToLocal(&iterator)) return false;
  if (!iterator->IsObject()) return Invalid(vm, "Expected an iterator");
  if (!iterator.As<Object>()->Get(ctx, Key(vm, "next")).ToLocal(&next)) return false;
  if (!next->IsFunction()) return Invalid(vm, "Expected an iterator next method");
  for (;;) {
    HandleScope scope(vm);
    Local<Value> item, done, element;
    if (!next.As<Function>()->Call(ctx, iterator, 0, nullptr).ToLocal(&item)) return false;
    if (!item->IsObject()) return Invalid(vm, "Expected an iterator result");
    if (!item.As<Object>()->Get(ctx, Key(vm, "done")).ToLocal(&done)) return false;
    if (done->BooleanValue(vm)) return true;
    if (!item.As<Object>()->Get(ctx, Key(vm, "value")).ToLocal(&element) || !consume(element)) return false;
  }
}

// JS conversions may recursively invoke another binding. Store only owned
// strings and rooted wrappers until the last user getter has run.
class Arguments {
 public:
  explicit Arguments(State& state) : state_(state), vm_(state.vm), ctx_(vm_->GetCurrentContext()) {}
  bool Read(DataShape, const Info&);
  std::vector<DataArg> args;

 private:
  State& state_;
  Isolate* vm_;
  Local<Context> ctx_;
  std::vector<std::vector<std::uint16_t>> strings_;

  bool Text(Local<Value> input, const char* fallback = nullptr) {
    Local<String> s;
    if (fallback && input->IsUndefined()) s = Key(vm_, fallback);
    else if (!input->ToString(ctx_).ToLocal(&s)) return false;
    const auto n = static_cast<Id>(s->Length());
    auto& text = strings_.emplace_back(n);
    if (n) s->Write(vm_, 0, n, text.data());
    args.push_back({DataArg::Text, n, 0, text.data()});
    return true;
  }
  void Number(double n) { args.push_back({DataArg::Number, 0, std::bit_cast<std::uint64_t>(n), nullptr}); }
  bool OptionalNumber(Local<Value> input) {
    if (input->IsUndefined()) {
      args.emplace_back();
      return true;
    }
    double n;
    if (!input->NumberValue(ctx_).To(&n)) return false;
    Number(n);
    return true;
  }
  bool Option(Local<Value> options, const char* key, Local<Value>& result) {
    if (options->IsNullOrUndefined()) {
      result = Undefined(vm_);
      return true;
    }
    if (!options->IsObject()) return Invalid(vm_, "Expected a dictionary");
    return options.As<Object>()->Get(ctx_, Key(vm_, key)).ToLocal(&result);
  }
  bool Flag(Local<Value> options, const char* name) {
    Local<Value> value;
    if (!Option(options, name, value)) return false;
    args.push_back({DataArg::Boolean, 0, value->BooleanValue(vm_), nullptr});
    return true;
  }
  bool Params(Local<Value>);
  bool Parts(const Info&, bool);
  bool Buffer(Local<Value>, DataArg&);
};

bool Arguments::Params(Local<Value> value) {
  if (value->IsUndefined()) return true;
  if (!value->IsObject()) return Text(value);
  auto object = value.As<Object>();
  Local<Value> iterator;
  if (!object->Get(ctx_, Symbol::GetIterator(vm_)).ToLocal(&iterator)) return false;
  args.push_back({DataArg::Pairs, 0, 0, nullptr});
  if (!iterator->IsNullOrUndefined()) {
    return Iterate(ctx_, value, iterator, [&](Local<Value> pair) {
      auto start = args.size();
      if (!Each(ctx_, pair, [&](Local<Value> item) { return Text(item); })) return false;
      return args.size() - start == 2 || Invalid(vm_, "Expected a name-value pair");
    });
  }
  Local<Array> keys;
  if (!object->GetOwnPropertyNames(ctx_, ALL_PROPERTIES, KeyConversionMode::kConvertToString).ToLocal(&keys))
    return false;
  for (Id i = 0; i < keys->Length(); ++i) {
    HandleScope scope(vm_);
    // A previous getter can delete a later key or change its enumerability.
    Local<Value> key, descriptor, enumerable, item;
    if (!keys->Get(ctx_, i).ToLocal(&key) ||
        !object->GetOwnPropertyDescriptor(ctx_, key.As<Name>()).ToLocal(&descriptor)) return false;
    if (descriptor->IsUndefined()) continue;
    if (!descriptor.As<Object>()->Get(ctx_, Key(vm_, "enumerable")).ToLocal(&enumerable)) return false;
    if (!enumerable->BooleanValue(vm_)) continue;
    if (!Text(key) || !object->Get(ctx_, key).ToLocal(&item) || !Text(item)) return false;
  }
  return true;
}

bool Arguments::Buffer(Local<Value> input, DataArg& out) {
  if (!input->IsArrayBuffer() && !input->IsArrayBufferView()) return Invalid(vm_, "Expected a BufferSource");
  const bool view = input->IsArrayBufferView();
  auto buffer = view ? input.As<ArrayBufferView>()->Buffer() : input.As<ArrayBuffer>();
  if (buffer->IsSharedArrayBuffer() || buffer->IsResizableByUserJavaScript())
    return Invalid(vm_, "Expected a fixed length ArrayBuffer");
  const auto offset = view ? input.As<ArrayBufferView>()->ByteOffset() : 0;
  const auto n = view ? input.As<ArrayBufferView>()->ByteLength() : buffer->ByteLength();
  if (n > std::numeric_limits<Id>::max() || offset > buffer->ByteLength() || n > buffer->ByteLength() - offset)
    return Invalid(vm_, "Invalid BufferSource range");
  out = {DataArg::Bytes, static_cast<Id>(n), 0,
         n ? static_cast<const std::uint8_t*>(buffer->Data()) + offset : nullptr};
  return true;
}

bool Arguments::Parts(const Info& info, bool file) {
  auto parts = Array::New(vm_);
  if (file || !info[0]->IsUndefined()) {
    if (!Each(ctx_, info[0], [&](Local<Value> value) {
          if (!value->IsObject()) return Text(value);
          const auto id = state_.Unwrap(value.As<Object>());
          if (id && bindings_is_blob(state_.session, id)) {
            args.push_back({DataArg::Handle, 0, id, nullptr});
          } else if (value->IsArrayBuffer() || value->IsArrayBufferView()) {
            args.push_back({DataArg::Bytes, 0, 0, nullptr});
          } else {
            return Text(value);
          }
          return parts->CreateDataProperty(ctx_, parts->Length(), value).FromMaybe(false);
        })) return false;
  }
  // File and Blob dictionaries follow inherited Web IDL declaration order.
  if (file) {
    if (!Text(info[1])) return false;
  } else {
    args.emplace_back();
  }
  auto options = info[file ? 2 : 1];
  Local<Value> value;
  if (!Option(options, "endings", value)) return false;
  bool native = false;
  if (!value->IsUndefined()) {
    Local<String> name;
    if (!value->ToString(ctx_).ToLocal(&name)) return false;
    native = name->StringEquals(Key(vm_, "native"));
    if (!native && !name->StringEquals(Key(vm_, "transparent"))) return Invalid(vm_, "Invalid endings");
  }
  args.push_back({DataArg::Boolean, 0, native, nullptr});
  if (!Option(options, "type", value) || !Text(value, "")) return false;
  if (file) {
    if (!Option(options, "lastModified", value) || !OptionalNumber(value)) return false;
  } else {
    args.emplace_back();
  }
  Id next = 0;
  for (auto& arg : args) {
    if (arg.tag == DataArg::Handle) ++next;
    if (arg.tag != DataArg::Bytes) continue;
    if (!parts->Get(ctx_, next++).ToLocal(&value) || !Buffer(value, arg)) return false;
  }
  return true;
}

bool Arguments::Read(DataShape shape, const Info& info) {
  switch (shape) {
    case DataShape::Empty: return true;
    case DataShape::Wrapped: {
      auto id = info[0]->IsObject() ? state_.Unwrap(info[0].As<Object>()) : 0;
      if (!id) return Invalid(vm_, "Expected a native object");
      args.push_back({DataArg::Handle, 0, id, nullptr});
      return true;
    }
    case DataShape::Text: return Text(info[0]);
    case DataShape::OptionalText: return Text(info[0], "");
    case DataShape::TwoTexts: return Text(info[0]) && Text(info[1]);
    case DataShape::OptionalSecond: return Text(info[0]) && (info[1]->IsUndefined() || Text(info[1]));
    case DataShape::Params: return Params(info[0]);
    case DataShape::ForEach: return info[0]->IsFunction() || Invalid(vm_, "Expected a function");
    case DataShape::Blob:
    case DataShape::File: return Parts(info, shape == DataShape::File);
    case DataShape::Slice: return OptionalNumber(info[0]) && OptionalNumber(info[1]) && Text(info[2], "");
    case DataShape::Decoder:
      return Text(info[0], "utf-8") && Flag(info[1], "fatal") && Flag(info[1], "ignoreBOM");
    case DataShape::Decode:
      args.push_back({DataArg::Bytes, 0, 0, nullptr});
      if (!info[0]->IsUndefined() && !info[0]->IsArrayBuffer() && !info[0]->IsArrayBufferView())
        return Invalid(vm_, "Expected a BufferSource");
      return Flag(info[1], "stream") && (info[0]->IsUndefined() || Buffer(info[0], args[0]));
    case DataShape::EncodeInto:
      if (!Text(info[0])) return false;
      if (!info[1]->IsUint8Array()) return Invalid(vm_, "Expected a Uint8Array");
      if (info[1].As<Uint8Array>()->Buffer()->IsResizableByUserJavaScript())
        return Invalid(vm_, "Expected a fixed length Uint8Array");
      Number(static_cast<double>(info[1].As<Uint8Array>()->Length()));
      return true;
    default: return false;
  }
}
}  // namespace

bool Each(Local<Context> ctx, Local<Value> iterable, const Consume& consume) {
  auto* vm = Isolate::GetCurrent();
  if (!iterable->IsObject()) return Invalid(vm, "Expected a sequence");
  Local<Value> method;
  return iterable.As<Object>()->Get(ctx, Symbol::GetIterator(vm)).ToLocal(&method) &&
         Iterate(ctx, iterable, method, consume);
}

bool ReadData(State& state, DataShape shape, Id slot, const Info& info, DataReply& out) {
  Arguments inputs(state);
  if (!inputs.Read(shape, info)) return false;
  auto realm = state.RealmId(state.vm->GetCurrentContext());
  return bindings_data(state.session, slot, realm, state.Unwrap(info.This()), inputs.args.data(),
                       inputs.args.size(), &out) || Invalid(state.vm, "Invalid data arguments");
}
}  // namespace pyv8c::bridge
