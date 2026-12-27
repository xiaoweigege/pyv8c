#include "bridge_base.h"
#include <Python.h>
#include "entry.h"
#include "execution.h"
#include "runtime.h"
#include "crossing.h"
#include <v8.h>

#include "convert.h"
#include "context.h"
#include "script.h"
#include "watchdog.h"

#include <memory>

using namespace v8;

namespace
{

// A character is at least a byte, and the stable ABI counts them without copying.
int64_t source_weight(PyObject* source)
{
    const Py_ssize_t length = PyUnicode_GetLength(source);
    return length > 0 ? static_cast<int64_t>(length) : 0;
}

}

PyTypeObject* script_type = NULL;

static int script_traverse(script_c* self, visitproc visit, void* arg) {
    Py_VISIT(self->py_context);
    Py_VISIT(self->py_isolate);
    Py_VISIT(self->source);
    Py_VISIT(self->script_name);
    Py_VISIT(self->compile_cache);
    return 0;
}

static int script_clear(script_c* self) {
    IsolateCleanupScope cleanup(self->isolate_state, (PyObject*)self, (int (*)(PyObject*))script_clear);
    if (!cleanup.ready()) return 0;
    self->registration.detach();
    self->script.Reset();
    if (self->isolate_state != nullptr && self->source != nullptr)
        self->isolate_state->account_external_memory(-source_weight(self->source));
    self->isolate_state = nullptr;
    Py_CLEAR(self->script_name);
    Py_CLEAR(self->source);
    Py_CLEAR(self->compile_cache);
    Py_CLEAR(self->py_context);
    Py_CLEAR(self->py_isolate);
    return 0;
}

static PyObject*
script_get_compile_cache(script_c* self, void*)
{
    if (self->compile_cache == nullptr)
        Py_RETURN_NONE;
    Py_INCREF(self->compile_cache);
    return self->compile_cache;
}

static PyGetSetDef script_getset[] = {
    {"compile_cache", (getter)PythonBoundary<script_get_compile_cache>::call,
     nullptr, "V8 code cache bytes for this source, to share with another isolate", nullptr},
    {nullptr, nullptr, nullptr, nullptr, nullptr},
};

static PyType_Slot script_slots[] = {
    {Py_tp_traverse, (void*)PythonBoundary<script_traverse>::call},
    {Py_tp_clear, (void*)PythonBoundary<script_clear>::call},
    {Py_tp_doc, (void*)"v8 Script"},
    {Py_tp_new, (void *)PythonBoundary<script_new>::call},
    {Py_tp_dealloc, (void *)PythonBoundary<script_dealloc>::call},
    {Py_tp_getset, (void*)script_getset},
    {0, NULL}};

static PyType_Spec script_spec = {
    "pyv8c.pyv8.Script",
    sizeof(script_c),
    0,
    Py_TPFLAGS_DEFAULT | Py_TPFLAGS_HAVE_GC,
    script_slots};

int 
script_type_init()
{
    script_type = (PyTypeObject *)PyType_FromSpec(&script_spec);
    if (script_type == NULL)
    {
        return -1;
    }
    return 0;
}

PyObject *
script_new(PyTypeObject *type, PyObject *args, PyObject *kwargs)
{
    if (!runtime_manager.ensure_initialized())
        return NULL;
    context_c *py_ctx;
    static const char *keywords[] = {"context", "source", "filename", "compile_cache", "opaque", "line_offset", NULL};
    PyObject *source;
    PyObject *filename = Py_None;
    PyObject *compile_cache = Py_None;
    int opaque = 0;
    int line_offset = 0;
    if (!PyArg_ParseTupleAndKeywords(args, kwargs, "OO|OOpi", (char **) keywords, &py_ctx, &source, &filename, &compile_cache, &opaque, &line_offset)) {
        return NULL;
    }
    if (line_offset < 0) {
        PyErr_SetString(PyExc_ValueError, "line_offset must be non-negative");
        return NULL;
    }
    if (compile_cache != Py_None && !PyBytes_Check(compile_cache)) {
        PyErr_SetString(PyExc_TypeError, "compile_cache must be bytes or None");
        return NULL;
    }
    if (!PyObject_TypeCheck((PyObject*)py_ctx, context_type)) {
        PyErr_SetString(PyExc_TypeError, "context must be an active Context instance");
        return NULL;
    }
    return script_from_source(type, py_ctx, source, filename, nullptr, compile_cache, opaque != 0, line_offset);
}

PyObject*
script_from_source(PyTypeObject* type, context_c* py_ctx, PyObject* source,
                   PyObject* filename, DeadlineScope* inherited_budget,
                   PyObject* compile_cache, bool opaque, int line_offset)
{
    ExecutionScope execution(py_ctx);
    if (!execution) return nullptr;
    auto* isolate_state = py_ctx->isolate_state;
    auto* isolate = execution.isolate();
    auto context = execution.context();
    JS_TRY

    if (!PyUnicode_Check(source))
    {
        PyErr_SetString(PyExc_TypeError, "source must be a string");
        return NULL;
    }
    if (filename != Py_None && !PyUnicode_Check(filename))
    {
        PyErr_SetString(PyExc_TypeError, "filename must be a string or None");
        return NULL;
    }
    DeadlineScope timeout_guard(py_ctx->timeout, isolate);
    if (inherited_budget == nullptr) timeout_guard.start();
    const bool supplied = compile_cache != nullptr && compile_cache != Py_None
                          && PyBytes_Size(compile_cache) > 0;
    bool cache_used = false;
    MaybeLocal<UnboundScript> maybe_script = script_compile(context, source, filename, compile_cache, &cache_used, opaque, line_offset);
    timeout_guard.stop();
    PY_PROPAGATE_JS;
    if (timeout_guard.terminated()) {
        PyErr_SetNone((PyObject*)js_terminated_type);
        return nullptr;
    }
    Local<UnboundScript> script;
    if (!maybe_script.ToLocal(&script))
    {
        PY_PROPAGATE_JS;
        PyErr_SetString(PyExc_RuntimeError, "failed to compile JavaScript");
        return NULL;
    }
    script_c *self = (script_c *)PyType_GenericAlloc(type, 0);
    PyErr_PROPAGATE(self);
    self->isolate_state = isolate_state;
    self->py_context = (PyObject*)py_ctx;
    Py_INCREF((PyObject*)py_ctx);
    self->registration.attach(py_ctx, (PyObject*)self, (int (*)(PyObject*))script_clear);
    self->script.Set(isolate_state, isolate, script);
    if (py_ctx->py_isolate != nullptr) {
        self->py_isolate = py_ctx->py_isolate;
        Py_INCREF(self->py_isolate);
    }
    Py_INCREF((PyObject*)filename);
    self->script_name = filename;
    Py_INCREF((PyObject*)source);
    self->source = source;
    isolate_state->account_external_memory(source_weight(source));
    // A cache the caller supplied and V8 accepted is kept. One it rejected, or
    // that the caller never had, is produced here for the next isolate.
    if (!supplied || !cache_used) {
        Local<UnboundScript> compiled;
        if (maybe_script.ToLocal(&compiled)) {
            std::unique_ptr<ScriptCompiler::CachedData> created(without_gil([&] {
                return ScriptCompiler::CreateCodeCache(compiled);
            }));
            if (created != nullptr && created->length > 0) {
                self->compile_cache = PyBytes_FromStringAndSize(
                    reinterpret_cast<const char*>(created->data), created->length);
                if (self->compile_cache == nullptr) PyErr_Clear();
            }
        }
    } else if (compile_cache != nullptr && compile_cache != Py_None) {
        self->compile_cache = compile_cache;
        Py_INCREF(self->compile_cache);
    }

    return (PyObject *) self;
}

MaybeLocal<UnboundScript> 
script_compile(Local<Context> context, PyObject *source, PyObject *filename,
               PyObject* compile_cache, bool* cache_used, bool opaque, int line_offset)
{
    Isolate* isolate = v8_compat::context_isolate(context);
    EscapableHandleScope hs(isolate);
    MaybeLocal<UnboundScript> maybe_script;
    // Source takes ownership of the cached data and deletes it. Do not hold a second owner.
    const bool supplied = compile_cache != nullptr && compile_cache != Py_None
                          && PyBytes_Size(compile_cache) > 0;
    ScriptCompiler::CachedData* cached = supplied
        ? new ScriptCompiler::CachedData(
              reinterpret_cast<const uint8_t*>(PyBytes_AsString(compile_cache)),
              static_cast<int>(PyBytes_Size(compile_cache)),
              ScriptCompiler::CachedData::BufferNotOwned)
        : nullptr;
    const auto options = cached == nullptr ? ScriptCompiler::kNoCompileOptions
                                           : ScriptCompiler::kConsumeCodeCache;
    if (filename != Py_None) {
        ScriptOrigin origin(js_from_py(filename, context), line_offset, 0, false, -1, {}, opaque, false, false);
        ScriptCompiler::Source js_source(js_from_py(source, context).As<String>(), origin, cached);
        maybe_script = without_gil([&] { return ScriptCompiler::CompileUnboundScript(isolate, &js_source, options); });
        if (cache_used != nullptr && supplied) *cache_used = !js_source.GetCachedData()->rejected;
    } else {
        ScriptOrigin unnamed(Local<Value>(), line_offset, 0, false, -1, {}, opaque, false, false);
        ScriptCompiler::Source js_source(js_from_py(source, context).As<String>(), unnamed, cached);
        maybe_script = without_gil([&] { return ScriptCompiler::CompileUnboundScript(isolate, &js_source, options); });
        if (cache_used != nullptr && supplied) *cache_used = !js_source.GetCachedData()->rejected;
    }
    Local<UnboundScript> script;
    if (!maybe_script.ToLocal(&script))
        return maybe_script;
    return hs.Escape(script);
}

void 
script_dealloc(script_c *self)
{
    PyObject_GC_UnTrack(self);
    script_clear(self);
    if (Py_REFCNT((PyObject*)self) != 0) return;
    TP_FREE_ABI3(script_type, self);
}
