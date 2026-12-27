#include "bridge_base.h"
#include <Python.h>
#include <v8.h>


#include "handle_resource.h"

typedef struct {
    PyObject_HEAD
    IsolateState* isolate_state;
    V8HandleSlot<v8::UnboundScript> script;
    PyObject* py_isolate;
    PyObject* py_context;
    HandleRegistration registration;
    PyObject *source;
    PyObject *script_name;
    // V8's serialized compile result (ScriptCompiler::CreateCodeCache), or NULL.
    // A second isolate of the same source deserializes instead of compiling again.
    PyObject *compile_cache;
} script_c;

extern PyTypeObject* script_type;

int script_type_init();
PyObject *script_new(PyTypeObject *type, PyObject *args, PyObject *kwargs);
class DeadlineScope;
// The optional borrowed budget must cover the caller's entire operation.
PyObject* script_from_source(PyTypeObject* type, context_c* context,
                             PyObject* source, PyObject* filename,
                             DeadlineScope* inherited_budget = nullptr,
                             PyObject* compile_cache = nullptr, bool opaque = false,
                             int line_offset = 0);
void script_dealloc(script_c *self);

// cache_used reports whether a supplied code cache was accepted.
v8::MaybeLocal<v8::UnboundScript> script_compile(v8::Local<v8::Context> context, PyObject *source, PyObject *filename,
                                                  PyObject* compile_cache = nullptr, bool* cache_used = nullptr,
                                                  bool opaque = false, int line_offset = 0);
