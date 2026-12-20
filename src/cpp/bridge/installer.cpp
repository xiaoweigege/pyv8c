#include "bridge/state.h"
#include <algorithm>
#include <stdexcept>
#include <string_view>
#include <vector>

namespace pyv8c::bridge {
namespace {
using namespace v8;
using Attr = PropertyAttribute;
using TemplateFn = Local<FunctionTemplate>;

struct Installation {
  State& state;
  Isolate* vm;
  const View& view;
  Local<Context> ctx;
  std::vector<TemplateFn> templates;
  std::vector<Local<Function>> constructors;

  Local<String> Text(Id offset) { return state.Text(offset); }
  Local<Name> Key(Id offset) {
    const std::string_view name(view.strings + offset);
    if (name == "Symbol(Symbol.iterator)") return Symbol::GetIterator(vm);
    if (name == "Symbol(Symbol.asyncIterator)") return Symbol::GetAsyncIterator(vm);
    if (name == "Symbol(Symbol.toStringTag)") return Symbol::GetToStringTag(vm);
    if (name == "Symbol(Symbol.unscopables)") return Symbol::GetUnscopables(vm);
    if (name == "Symbol(Symbol.toPrimitive)") return Symbol::GetToPrimitive(vm);
    return Text(offset);
  }
  TemplateFn FunctionFor(const Member& m, bool setter = false) {
    auto data = Integer::NewFromUnsigned(vm, setter ? m.setter : m.slot);
    auto fn =
        FunctionTemplate::New(vm, State::Call, data, {}, setter ? 1 : m.length, ConstructorBehavior::kThrow);
    auto name = Text(m.name);
    if (m.kind == Kind::Accessor) {
      auto prefix = setter ? String::NewFromUtf8Literal(vm, "set ") : String::NewFromUtf8Literal(vm, "get ");
      name = String::Concat(vm, prefix, name);
    }
    fn->SetClassName(name);
    return fn;
  }
  Local<Integer> Constant(const Member& m) {
    return m.length ? Integer::New(vm, static_cast<int32_t>(m.value)) : Integer::NewFromUnsigned(vm, m.value);
  }
  TemplateFn MakeTemplate(Id i) {
    const auto& row = view.interfaces[i];
    auto fn = row.slot == absent
                  ? FunctionTemplate::New(vm)
                  : FunctionTemplate::New(vm, State::Call, Integer::NewFromUnsigned(vm, row.slot));
    if (row.shape == Shape::Callback)
      fn->RemovePrototype();
    else if (row.prototype_flags == 7)
      fn->ReadOnlyPrototype();
    fn->SetClassName(Text(row.name));
    fn->SetLength(row.length);
    if (row.parent != absent) fn->Inherit(templates[row.parent]);
    auto instance = fn->InstanceTemplate();
    instance->SetInternalFieldCount(1);
    for (const auto& m : state.Members(row)) {
      if (m.site != Site::Instance) continue;
      auto key = Key(m.name);
      auto flags = static_cast<Attr>(m.flags);
      switch (m.kind) {
        case Kind::Accessor:
          instance->SetAccessorProperty(key, FunctionFor(m),
                                        m.setter == absent ? TemplateFn{} : FunctionFor(m, true), flags);
          break;
        case Kind::Method:
          instance->Set(key, FunctionFor(m), flags);
          break;
        case Kind::Constant:
          instance->Set(key, Constant(m), flags);
          break;
        case Kind::ObjectIntrinsic:
          instance->SetIntrinsicDataProperty(key, kObjProto_valueOf, flags);
          break;
        case Kind::Undefined:
          instance->Set(key, Undefined(vm), flags);
          break;
        default:
          throw std::logic_error("unknown instance installation");
      }
    }
    return fn;
  }
  bool InstallSite(Id i, Site site, Local<Object> object) {
    const auto& row = view.interfaces[i];
    const auto rows = state.Members(row);
    if (site == Site::Prototype &&
        !object->Delete(ctx, String::NewFromUtf8Literal(vm, "constructor")).FromMaybe(false))
      return false;
    for (const auto& m : rows) {
      if (m.site != site) continue;
      auto key = Key(m.name);
      auto flags = static_cast<Attr>(m.flags);
      Local<Value> value;
      switch (m.kind) {
        case Kind::Accessor: {
          Local<Function> get, set;
          if (!FunctionFor(m)->GetFunction(ctx).ToLocal(&get) ||
              (m.setter != absent && !FunctionFor(m, true)->GetFunction(ctx).ToLocal(&set)))
            return false;
          PropertyDescriptor desc(get, set);
          desc.set_enumerable(!(flags & DontEnum));
          desc.set_configurable(!(flags & DontDelete));
          if (!object->DefineProperty(ctx, key, desc).FromMaybe(false)) return false;
          continue;
        }
        case Kind::Constant:
          value = Constant(m);
          break;
        case Kind::Constructor:
          value = constructors[i];
          break;
        case Kind::ToStringTag:
          value = Text(row.name);
          break;
        case Kind::Method: {
          Local<Function> method;
          if (!FunctionFor(m)->GetFunction(ctx).ToLocal(&method)) return false;
          value = method;
          break;
        }
        case Kind::Unscopables: {
          auto record = Object::New(vm, Null(vm), nullptr, nullptr, 0);
          std::vector<Id> keys;
          for (auto& arg : rows)
            if (arg.unscopable) keys.push_back(arg.name);
          std::ranges::sort(keys, {}, [&](Id n) { return std::string_view(view.strings + n); });
          for (auto n : keys)
            if (!record->CreateDataProperty(ctx, Text(n), True(vm)).FromMaybe(false)) return false;
          value = record;
          break;
        }
        case Kind::ArrayIntrinsic:
        case Kind::ObjectIntrinsic:
        case Kind::Alias: {
          auto source = object;
          if (m.kind == Kind::ArrayIntrinsic) source = Array::New(vm)->GetPrototype().As<Object>();
          if (m.kind == Kind::ObjectIntrinsic) source = Object::New(vm)->GetPrototype().As<Object>();
          if (!source->Get(ctx, Text(m.value)).ToLocal(&value) || !value->IsFunction()) return false;
          break;
        }
        case Kind::Undefined:
          value = Undefined(vm);
          break;
      }
      if (value.IsEmpty() || !object->DefineOwnProperty(ctx, key, value, flags).FromMaybe(false))
        return false;
    }
    return true;
  }
  Local<Context> Create(MicrotaskQueue* queue) {
    templates.resize(view.count);
    constructors.resize(view.count);
    for (Id i = 0; i < view.count; ++i) {
      if (view.interfaces[i].shape != Shape::Namespace) templates[i] = MakeTemplate(i);
    }
    ctx = Context::New(vm, nullptr, templates[view.window]->InstanceTemplate(), {}, {}, queue);
    if (ctx.IsEmpty()) return {};
    Context::Scope scope(ctx);
    ctx->SetEmbedderData(State::kState, External::New(vm, &state, kExternalPointerTypeTagDefault));
    ctx->SetEmbedderData(State::kBrands + view.count + 3, Undefined(vm));
    for (Id i = 0; i < view.count; ++i) {
      const auto& row = view.interfaces[i];
      Local<Object> object;
      if (row.shape == Shape::Namespace)
        object = Object::New(vm);
      else {
        auto& fn = constructors[i];
        if (!templates[i]->GetFunction(ctx).ToLocal(&fn)) return {};
        ctx->SetEmbedderDataV2(State::kBrands + i, templates[i]->InstanceTemplate());
        auto parent = row.parent;
        while (parent != absent && view.interfaces[parent].shape == Shape::Prototype)
          parent = view.interfaces[parent].parent;
        if (parent != absent && !fn->SetPrototype(ctx, constructors[parent]).FromMaybe(false)) return {};
        if (row.shape != Shape::Callback) {
          Local<Value> prototype;
          if (!fn->Get(ctx, String::NewFromUtf8Literal(vm, "prototype")).ToLocal(&prototype) ||
              !prototype->IsObject() || !InstallSite(i, Site::Prototype, prototype.As<Object>()))
            return {};
        }
        if (row.shape == Shape::Prototype) continue;
        object = fn;
      }
      if (!InstallSite(i, Site::Interface, object) ||
          !ctx->Global()
               ->DefineOwnProperty(ctx, Text(row.name), object, static_cast<Attr>(row.flags))
               .FromMaybe(false))
        throw std::runtime_error(std::string("unable to install ") + (view.strings + row.name));
    }
    return ctx;
  }
};
}  // namespace
v8::Local<v8::Context> State::Install(v8::MicrotaskQueue* queue) {
  v8::TryCatch catcher(vm);
  Installation installer{*this, vm, view};
  auto result = installer.Create(queue);
  if (result.IsEmpty() && catcher.HasCaught()) {
    v8::String::Utf8Value message(vm, catcher.Exception());
    throw std::runtime_error(*message ? *message : "V8 template installation failed");
  }
  return result;
}
}  // namespace pyv8c::bridge
