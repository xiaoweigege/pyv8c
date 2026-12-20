#ifndef PYV8_NATIVE_MEMBERS_H
#define PYV8_NATIVE_MEMBERS_H

#include <Python.h>
#include <v8.h>

// Members a page calls in a loop, answered in C++ without the GIL.
//
// The Python callback stays the definition: it names a native variant with
// ``__v8_native__ = "<name>"``, and the variant answers only the cases it can prove
// identical -- plain arguments, an active untraced realm -- handing everything else
// (conversions that run script, errors, tracing) to the Python callback unchanged.
// Read once while a template is built, never per call.

// ``pyv8.ClockCell``: a document clock's origin and resolution, readable without the GIL.
// ``pyv8.GeometryStamp`` / ``pyv8.ComputedSizeCell``: a live layout snapshot's used
// CSS sizes, readable from a named getter without the GIL.
int native_members_init(PyObject* module);

// The native callback for an operation, or nullptr when *callback* names none.
v8::FunctionCallback native_operation(PyObject* callback);
// The native callback for an attribute getter, or nullptr when *getter* names none.
v8::FunctionCallback native_attribute_getter(PyObject* getter);
// Named interceptor: used computed sizes from a GeometryStamp, else Python.
v8::Intercepted native_named_getter(v8::Local<v8::Name> name,
                                    const v8::PropertyCallbackInfo<v8::Value>& info);

// Bind a Python CSSStyleDeclaration / DOMRect onto a native NewInstance that
// has no MAGIC field yet. GIL must be held. True when the holder now has one.
bool native_attach_host_facade(v8::Local<v8::Object> holder, v8::Local<v8::Context> context);

// Drop a V8 private on the wrapper for *object*, named as ForApi(*name*).
PyObject* native_clear_private(PyObject* self, PyObject* args);

#endif
