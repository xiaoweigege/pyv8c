// Pair iteration, as Chromium's PairSyncIterable gives it to an interface: the
// binding installs the views, the host only answers "the pair at index N".
#include "bridge_base.h"
#include <v8.h>
#include <Python.h>

#include <string>
#include <vector>

#include "crossing.h"
#include "callback_boundary.h"
#include "convert.h"
#include "pyclass.h"
#include "idl_spec.h"
#include "pyclass_handlers.h"
#include "iterable.h"

using namespace v8;

enum PairIteratorKind {
    kPairKeys = 0,
    kPairValues = 1,
    kPairEntries = 2,
};

// A private weak host object retains the cursor without entering the function cache.
enum { kPairReceiverField = 0, kPairKindField = 1, kPairSourceField = 2, kPairFieldCount = 3 };

static bool pair_iterable(const py_class* self)
{
    return self->idl_spec != nullptr && ((IdlSpec*)self->idl_spec)->iteration_kind >= kIterationPair;
}

static void pair_illegal_invocation(Isolate* isolate)
{
    isolate->ThrowException(Exception::TypeError(JSTR("Illegal invocation")));
}

static void pair_result(Isolate* isolate, Local<Context> context,
                        const FunctionCallbackInfo<Value>& info,
                        bool done, Local<Value> value)
{
    Local<Object> result = Object::New(isolate);
    if (!result->CreateDataProperty(context, JSTR("done"),
                                    done ? True(isolate).As<Value>() : False(isolate).As<Value>()).FromMaybe(false) ||
        !result->CreateDataProperty(context, JSTR("value"), value).FromMaybe(false))
        return;
    info.GetReturnValue().Set(result);
}

static Local<Object> create_iteration_source(py_class* self, Local<Object> receiver, Local<Context> context)
{
    auto* isolate = v8_compat::context_isolate(context);
    if (receiver->InternalFieldCount() < 2 ||
        receiver->GetInternalField(0) != self->isolate_state->v8_string(V8StringId::PythonObjectMagic)) {
        pair_illegal_invocation(isolate); return {};
    }
    PyObject* instance = IsolateState::python_object(receiver);
    if (instance == nullptr) { js_throw_py(); return {}; }
    const int matches = PyObject_IsInstance(instance, self->cls);
    if (matches < 0) { js_throw_py(); return {}; }
    if (!matches) { pair_illegal_invocation(isolate); return {}; }
    PyObject* callback = ((IdlSpec*)self->idl_spec)->iteration_source;
    Py_XINCREF(callback);
    PyOwnedRef factory(callback);
    if (factory.get() == nullptr) { js_throw_py(); return {}; }
    PyObject* args[] = {instance};
    PyOwnedRef source(call_handler(factory.get(), args, 1));
    if (source.get() == nullptr) { js_throw_py(); return {}; }
    if (!context_check_callback(context)) return {};
    if (!PyCallable_Check(source.get())) {
        isolate->ThrowException(Exception::TypeError(JSTR("iteration source factory must return a callable")));
        return {};
    }
    auto templ = ObjectTemplate::New(isolate);
    templ->SetInternalFieldCount(2);
    Local<Object> holder;
    if (!templ->NewInstance(context).ToLocal(&holder)) return {};
    if (!self->isolate_state->track_python_object(holder, source.get(), context_from_v8(context))) {
        js_throw_py(); return {};
    }
    return holder;
}

static void pair_iterator_next(const FunctionCallbackInfo<Value>& info)
{
    SETUP;
    if (!context_check_callback(context)) return;
    auto* self = (py_class*)IsolateState::callback_target(info.Data());
    if (self == nullptr) { js_throw_py(); return; }
    Local<Object> iterator = info.This();
    Local<Context> owner_context;
    if (!iterator->GetCreationContext().ToLocal(&owner_context) ||
        !context_check_callback(owner_context)) return;
    PyObject* cached = context_registry_get(context_from_v8(owner_context), self->cls_name, REGISTRY_TEMPLATE);
    if (cached == nullptr || !PyObject_TypeCheck(cached, py_class_type)) {
        pair_illegal_invocation(isolate); return;
    }
    auto* owner = (py_class*)cached;
    if (owner->cls != self->cls || owner->iterator_templ.IsEmpty() ||
        !owner->iterator_templ.Get(isolate)->HasInstance(iterator) ||
        iterator->InternalFieldCount() != kPairFieldCount) {
        pair_illegal_invocation(isolate); return;
    }
    Local<Value> source = iterator->GetInternalField(kPairSourceField).As<Value>();
    if (!source->IsObject()) { pair_illegal_invocation(isolate); return; }
    PyObject* callable = IsolateState::python_object(source.As<Object>());
    if (callable == nullptr) { js_throw_py(); return; }
    PyOwnedRef keep_callable(PyV8_NewRef(callable));
    PyOwnedRef item(PyObject_Vectorcall(keep_callable.get(), nullptr, 0, nullptr));
    if (item.get() == nullptr) { js_throw_py(); return; }
    if (!context_check_callback(context)) return;
    if (item.get() == Py_None) {
        pair_result(isolate, context, info, true, Undefined(isolate));
        return;
    }
    PyOwnedRef sequence(PySequence_Fast(item.get(), "iteration source must return a pair or None"));
    if (sequence.get() == nullptr) { js_throw_py(); return; }
    if (PySequence_Size(sequence.get()) != 2) {
        isolate->ThrowException(Exception::TypeError(JSTR("iteration source must return a pair or None")));
        return;
    }
    PyOwnedRef py_key(PySequence_GetItem(sequence.get(), 0));
    PyOwnedRef py_value(PySequence_GetItem(sequence.get(), 1));
    if (py_key.get() == nullptr || py_value.get() == nullptr) { js_throw_py(); return; }
    Local<Value> key = js_from_py(py_key.get(), context), value = js_from_py(py_value.get(), context);
    if (key.IsEmpty() || value.IsEmpty() || PyErr_Occurred()) { js_throw_py(); return; }
    Local<Array> entry = Array::New(isolate, 2);
    if (!entry->CreateDataProperty(context, 0, key).FromMaybe(false) ||
        !entry->CreateDataProperty(context, 1, value).FromMaybe(false)) return;
    const int kind = iterator->GetInternalField(kPairKindField).As<Int32>()->Value();
    pair_result(isolate, context, info, false, kind == kPairKeys ? key : kind == kPairValues ? value : entry.As<Value>());
}

static bool select_iteration_realm(py_class*& self, Local<Object> receiver, Local<Context>& context)
{
    auto* isolate = v8_compat::context_isolate(context);
    if (receiver->InternalFieldCount() < 2 ||
        receiver->GetInternalField(0) != self->isolate_state->v8_string(V8StringId::PythonObjectMagic)) {
        pair_illegal_invocation(isolate); return false;
    }
    if (!receiver->GetCreationContext().ToLocal(&context) || !context_check_callback(context)) return false;
    auto* owner = context_from_v8(context);
    PyObject* cached = context_registry_get(owner, self->cls_name, REGISTRY_TEMPLATE);
    if (cached == nullptr || !PyObject_TypeCheck(cached, py_class_type)) {
        pair_illegal_invocation(isolate); return false;
    }
    auto* target = (py_class*)cached;
    if (target->cls != self->cls || target->iterator_templ.IsEmpty()) {
        pair_illegal_invocation(isolate); return false;
    }
    self = target;
    return true;
}

static void pair_view(const FunctionCallbackInfo<Value>& info, PairIteratorKind kind)
{
    SETUP;
    if (!context_check_callback(context)) return;
    py_class* self = (py_class*)IsolateState::callback_target(info.Data());
    if (self == nullptr) { js_throw_py(); return; }
    if (!select_iteration_realm(self, info.This(), context)) return;
    Context::Scope receiver_realm(context);
    Local<FunctionTemplate> iterator_template = self->iterator_templ.Get(isolate);
    if (iterator_template.IsEmpty()) { pair_illegal_invocation(isolate); return; }
    Local<Function> constructor;
    Local<Object> iterator;
    if (!without_gil([&] { return iterator_template->GetFunction(context).ToLocal(&constructor); }) ||
        !without_gil([&] { return constructor->NewInstance(context).ToLocal(&iterator); }))
    {
        js_throw_py();
        return;
    }
    auto source = create_iteration_source(self, info.This(), context);
    if (source.IsEmpty()) return;
    iterator->SetInternalField(kPairSourceField, source);
    iterator->SetInternalField(kPairReceiverField, info.This());
    iterator->SetInternalField(kPairKindField, Int32::New(isolate, (int)kind));
    info.GetReturnValue().Set(iterator);
}

static void pair_iterator_keys(const FunctionCallbackInfo<Value>& info) { pair_view(info, kPairKeys); }
static void pair_iterator_values(const FunctionCallbackInfo<Value>& info) { pair_view(info, kPairValues); }
static void pair_iterator_entries(const FunctionCallbackInfo<Value>& info) { pair_view(info, kPairEntries); }

static void pair_for_each(const FunctionCallbackInfo<Value>& info)
{
    SETUP;
    if (!context_check_callback(context)) return;
    if (info.Length() < 1 || !info[0]->IsFunction()) {
        isolate->ThrowException(Exception::TypeError(JSTR("forEach callback must be callable")));
        return;
    }
    py_class* self = (py_class*)IsolateState::callback_target(info.Data());
    if (self == nullptr) { js_throw_py(); return; }
    if (!select_iteration_realm(self, info.This(), context)) return;
    Context::Scope receiver_realm(context);
    Local<Function> constructor;
    Local<Object> iterator;
    if (!self->iterator_templ.Get(isolate)->GetFunction(context).ToLocal(&constructor) ||
        !constructor->NewInstance(context).ToLocal(&iterator)) return;
    auto source = create_iteration_source(self, info.This(), context);
    if (source.IsEmpty()) return;
    iterator->SetInternalField(kPairSourceField, source);
    iterator->SetInternalField(kPairReceiverField, info.This());
    iterator->SetInternalField(kPairKindField, Int32::New(isolate, kPairEntries));
    Local<Function> next;
    auto next_template = FunctionTemplate::New(isolate, CallbackBoundary<pair_iterator_next>::call,
        info.Data(), Signature::New(isolate, self->iterator_templ.Get(isolate)), 0, ConstructorBehavior::kThrow);
    if (!next_template->GetFunction(context).ToLocal(&next)) return;
    Local<Value> this_arg = info.Length() > 1 ? info[1] : Undefined(isolate).As<Value>();
    for (;;) {
        Local<Value> result;
        if (!without_gil([&] { return next->Call(context, iterator, 0, nullptr).ToLocal(&result); })) return;
        Local<Value> done, entry;
        if (!result.As<Object>()->Get(context, V8String(isolate, "done")).ToLocal(&done)) return;
        if (done->BooleanValue(isolate)) return;
        if (!result.As<Object>()->Get(context, V8String(isolate, "value")).ToLocal(&entry)) return;
        Local<Value> args[3];
        if (!entry.As<Object>()->Get(context, 1).ToLocal(&args[0]) ||
            !entry.As<Object>()->Get(context, 0).ToLocal(&args[1])) return;
        args[2] = info.This();
        Local<Value> ignored;
        if (!without_gil([&] { return info[0].As<Function>()->Call(context, this_arg, 3, args).ToLocal(&ignored); })) return;
    }
}

static Local<Object> prototype_object_of(Isolate* isolate, Local<Context> context,
                                         Local<FunctionTemplate> templ)
{
    Local<Function> function;
    if (!without_gil([&] { return templ->GetFunction(context).ToLocal(&function); }))
        return Local<Object>();
    Local<Value> value;
    if (!function->Get(context, V8String(isolate, "prototype")).ToLocal(&value) || !value->IsObject())
        return Local<Object>();
    return value.As<Object>();
}

bool install_sync_iterable(Isolate* isolate, py_class* self, Local<External> js_self,
                           Local<FunctionTemplate> interface_template, Local<Signature> signature)
{
    if (self->idl_spec == nullptr) return true;
    const auto& config = *(IdlSpec*)self->idl_spec;
    if (config.iteration_kind == kIterationIndexed) {
        const int64_t flag = config.array_methods;
        auto prototype = interface_template->PrototypeTemplate();
        if (flag & 1) prototype->SetIntrinsicDataProperty(Symbol::GetIterator(isolate), kArrayProto_values, DontEnum);
        if (flag & 2) prototype->SetIntrinsicDataProperty(V8String(isolate, "entries"), kArrayProto_entries, v8::None);
        if (flag & 4) prototype->SetIntrinsicDataProperty(V8String(isolate, "keys"), kArrayProto_keys, v8::None);
        if (flag & 8) prototype->SetIntrinsicDataProperty(V8String(isolate, "values"), kArrayProto_values, v8::None);
        if (flag & 16) prototype->SetIntrinsicDataProperty(V8String(isolate, "forEach"), kArrayProto_forEach, v8::None);
        return true;
    }
    (void)signature;
    if (!pair_iterable(self))
        return true;
    const char* class_name = PyUnicode_AsUTF8_abi3(self->cls_name);
    if (class_name == nullptr)
        return false;
    std::string iterator_name(class_name);
    iterator_name += " Iterator";
    Local<String> tag = V8String(isolate, iterator_name.c_str());

    // The iterator's prototype inherits V8's own %IteratorPrototype%, as Chromium
    // builds it.
    Local<FunctionTemplate> iterator = FunctionTemplate::New(
        isolate, nullptr, Local<Value>(), Local<Signature>(), 0, ConstructorBehavior::kAllow);
    Local<FunctionTemplate> intrinsic = FunctionTemplate::New(
        isolate, nullptr, Local<Value>(), Local<Signature>(), 0, ConstructorBehavior::kThrow);
    intrinsic->RemovePrototype();
    intrinsic->SetIntrinsicDataProperty(V8String(isolate, "prototype"), Intrinsic::kIteratorPrototype);
    iterator->Inherit(intrinsic);
    iterator->ReadOnlyPrototype();
    iterator->SetClassName(tag);
    iterator->PrototypeTemplate()->Set(Symbol::GetToStringTag(isolate), tag,
                                       static_cast<PropertyAttribute>(ReadOnly | DontEnum));
    Local<FunctionTemplate> next = FunctionTemplate::New(
        isolate, CallbackBoundary<pair_iterator_next>::call, js_self,
        Local<Signature>(), 0, ConstructorBehavior::kThrow);
    next->SetClassName(V8String(isolate, "next"));
    iterator->PrototypeTemplate()->Set(V8String(isolate, "next"), next, v8::None);
    iterator->InstanceTemplate()->SetInternalFieldCount(kPairFieldCount);
    self->iterator_templ.Set(self->isolate_state, isolate, iterator);
    return true;
}

// Blink installs a pair or set interface's prototype members in the IDL document's order, the
// iteration views among them, and the constructor after them all.  The template already holds
// the ordinary members; the views are made here, while the context exists.
struct OwnDescriptor
{
    bool accessor = false;
    Local<Value> value;
    Local<Value> getter;
    Local<Value> setter;
    bool writable = false;
    bool enumerable = false;
    bool configurable = false;
};

static bool read_own_descriptor(Local<Context> context, Local<Object> object, Local<String> name,
                                bool* found, OwnDescriptor* out)
{
    Isolate* isolate = v8_compat::context_isolate(context);
    Local<Value> descriptor;
    if (!object->GetOwnPropertyDescriptor(context, name).ToLocal(&descriptor)) return false;
    *found = descriptor->IsObject();
    if (!*found) return true;
    Local<Object> desc = descriptor.As<Object>();
    Local<Value> flag;
    if (!desc->Get(context, V8String(isolate, "enumerable")).ToLocal(&flag)) return false;
    out->enumerable = flag->BooleanValue(isolate);
    if (!desc->Get(context, V8String(isolate, "configurable")).ToLocal(&flag)) return false;
    out->configurable = flag->BooleanValue(isolate);
    if (!desc->HasOwnProperty(context, V8String(isolate, "get")).To(&out->accessor)) return false;
    if (out->accessor) {
        if (!desc->Get(context, V8String(isolate, "get")).ToLocal(&out->getter) ||
            !desc->Get(context, V8String(isolate, "set")).ToLocal(&out->setter)) return false;
        return true;
    }
    if (!desc->Get(context, V8String(isolate, "value")).ToLocal(&out->value) ||
        !desc->Get(context, V8String(isolate, "writable")).ToLocal(&flag)) return false;
    out->writable = flag->BooleanValue(isolate);
    return true;
}

static bool define_own_descriptor(Local<Context> context, Local<Object> object, Local<String> name,
                                  const OwnDescriptor& descriptor)
{
    bool defined = false;
    if (descriptor.accessor) {
        PropertyDescriptor property(descriptor.getter, descriptor.setter);
        property.set_enumerable(descriptor.enumerable);
        property.set_configurable(descriptor.configurable);
        if (!object->DefineProperty(context, name, property).To(&defined)) return false;
    } else {
        PropertyDescriptor property(descriptor.value, descriptor.writable);
        property.set_enumerable(descriptor.enumerable);
        property.set_configurable(descriptor.configurable);
        if (!object->DefineProperty(context, name, property).To(&defined)) return false;
    }
    return defined;
}

static Local<Function> iterator_view_function(Isolate* isolate, Local<Context> context,
                                              Local<External> anchor, const char* name,
                                              FunctionCallback callback, int length)
{
    Local<FunctionTemplate> templ = FunctionTemplate::New(
        isolate, callback, anchor, Local<Signature>(), length, ConstructorBehavior::kThrow);
    templ->SetClassName(V8String(isolate, name));
    Local<Function> function;
    if (!without_gil([&] { return templ->GetFunction(context).ToLocal(&function); }))
    {
        js_throw_py();
        return Local<Function>();
    }
    return function;
}

void install_sync_iterator_prototype(py_class* self, Local<Context> context)
{
    if (!pair_iterable(self) || self->iterator_templ.IsEmpty())
        return;
    Isolate* isolate = v8_compat::context_isolate(context);
    Local<Object> iterator_prototype =
        prototype_object_of(isolate, context, self->iterator_templ.Get(isolate));
    if (!iterator_prototype.IsEmpty())
        properties_delete_constructor(iterator_prototype, context);
    Local<Object> prototype = prototype_object_of(isolate, context, self->templ.Get(isolate));
    if (prototype.IsEmpty())
        return;

    // On the prototype object, not its template: a member left to a placeholder
    // has one there by now, and these are what the page must reach instead.
    Local<External> anchor = self->isolate_state->callback_data(
        context_from_v8(context), (PyObject*)self);
    if (anchor.IsEmpty())
        return;
    const auto& config = *(IdlSpec*)self->idl_spec;

    std::vector<std::string> names;
    if (config.prototype_member_order != nullptr) {
        Py_ssize_t count = PyTuple_Size(config.prototype_member_order);
        for (Py_ssize_t index = 0; index < count; ++index) {
            const char* name = PyUnicode_AsUTF8_abi3(PyTuple_GetItem(config.prototype_member_order, index));
            if (name == nullptr) { js_throw_py(); return; }
            names.emplace_back(name);
        }
    } else {
        names = {"entries", "forEach", "keys", "values"};
        if (config.iteration_kind == kIterationSet) names.insert(names.begin() + 2, "has");
    }

    struct Pending { Local<String> name; OwnDescriptor descriptor; };
    std::vector<Pending> pending;
    const std::string default_name = config.iteration_kind == kIterationSet ? "values" : "entries";
    Local<Function> default_method;
    for (const std::string& member : names)
    {
        if (member == "entries" || member == "keys" || member == "values")
        {
            const int bit = member == "entries" ? 2 : (member == "keys" ? 4 : 8);
            const bool is_default = member == default_name;
            if (!(config.iteration_methods & bit) && !(is_default && (config.iteration_methods & 1)))
                continue;
            FunctionCallback callback = member == "entries" ? CallbackBoundary<pair_iterator_entries>::call
                                        : member == "keys"  ? CallbackBoundary<pair_iterator_keys>::call
                                                            : CallbackBoundary<pair_iterator_values>::call;
            Local<Function> function = iterator_view_function(isolate, context, anchor, member.c_str(), callback, 0);
            if (function.IsEmpty()) return;
            if (is_default) default_method = function;
            if (!(config.iteration_methods & bit)) continue;
            OwnDescriptor descriptor;
            descriptor.value = function;
            descriptor.writable = true;
            descriptor.enumerable = true;
            descriptor.configurable = true;
            pending.push_back({V8String(isolate, member.c_str()), descriptor});
            continue;
        }
        if (member == "forEach")
        {
            if (!(config.iteration_methods & 16)) continue;
            Local<Function> function = iterator_view_function(
                isolate, context, anchor, "forEach", CallbackBoundary<pair_for_each>::call, 1);
            if (function.IsEmpty()) return;
            OwnDescriptor descriptor;
            descriptor.value = function;
            descriptor.writable = true;
            descriptor.enumerable = true;
            descriptor.configurable = true;
            pending.push_back({V8String(isolate, "forEach"), descriptor});
            continue;
        }
        Local<String> key = V8String(isolate, member.c_str());
        bool found = false;
        OwnDescriptor descriptor;
        if (!read_own_descriptor(context, prototype, key, &found, &descriptor)) return;
        if (!found || !descriptor.configurable) continue;
        bool removed = false;
        if (!prototype->Delete(context, key).To(&removed) || !removed) return;
        pending.push_back({key, descriptor});
    }
    for (const Pending& member : pending)
        if (!define_own_descriptor(context, prototype, member.name, member.descriptor)) return;

    // The constructor belongs after every interface member.
    Local<String> constructor_name = V8String(isolate, "constructor");
    bool has_constructor = false;
    OwnDescriptor constructor;
    if (!read_own_descriptor(context, prototype, constructor_name, &has_constructor, &constructor))
        return;
    if (has_constructor && constructor.configurable) {
        bool removed = false;
        if (!prototype->Delete(context, constructor_name).To(&removed) || !removed) return;
        if (!define_own_descriptor(context, prototype, constructor_name, constructor)) return;
    }

    // The default method is entries for pairs and values for sets.
    if ((config.iteration_methods & 1) && !default_method.IsEmpty())
        prototype->DefineOwnProperty(context, Symbol::GetIterator(isolate), default_method,
                                     static_cast<PropertyAttribute>(DontEnum)).ToChecked();
}
