#include "bridge_base.h"
#include <v8.h>
#include <Python.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <limits>
#include <numeric>
#include <string>
#include <vector>

#if defined(__APPLE__)
#include <mach/mach_time.h>
#elif defined(_WIN32)
#include <windows.h>
#else
#include <time.h>
#endif

#include "callback_boundary.h"
#include "context.h"
#include "convert.h"
#include "isolate_state.h"
#include "native_members.h"
#include "pyclass.h"
#include "pyclass_handlers.h"
#include "runtime.h"
#include "sha.h"
#include "handle_resource.h"
#include "v8_compat.h"

using namespace v8;

// See native_members.h.  Every variant here has the same shape: try the case it can
// answer from V8 alone, and otherwise hand the call, untouched, to the Python callback
// through the boundary that takes the GIL.  The fast cases matter because a page calls
// them in a loop -- a Turnstile challenge's workers read ``self.performance`` and call
// ``performance.now()``, ``TextEncoder.encode`` and ``atob`` tens of thousands of times
// -- and each Python call took the GIL that every other page in the process waits for.

namespace {

// Whether the realm running this call may be answered without Python: it is active
// and not traced (a traced realm reports every member access from Python).  Plain C
// fields only: no GIL is held here.
bool fast_path_open(Isolate* isolate, Local<Context>* current)
{
    *current = isolate->GetCurrentContext();
    if (current->IsEmpty()) return false;
    context_c* owner = context_from_v8(*current);
    return owner != nullptr && context_is_active(owner) &&
           !(owner->trace && owner->trace_callback != nullptr);
}

bool exception_pending(Isolate* isolate)
{
    return isolate->HasPendingException() || isolate->IsExecutionTerminating();
}

bool native_members_disabled()
{
    static const bool disabled = [] {
        const char* setting = std::getenv("PYV8_NATIVE_MEMBERS");
        return setting != nullptr && std::string(setting) == "0";
    }();
    return disabled;
}

bool same_realm_receiver(const FunctionCallbackInfo<Value>& info, Local<Context> current);

// ---------------------------------------------------------------- forgiving base64

constexpr char kAlphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

int8_t sextet(uint8_t character)
{
    if (character >= 'A' && character <= 'Z') return static_cast<int8_t>(character - 'A');
    if (character >= 'a' && character <= 'z') return static_cast<int8_t>(character - 'a' + 26);
    if (character >= '0' && character <= '9') return static_cast<int8_t>(character - '0' + 52);
    if (character == '+') return 62;
    if (character == '/') return 63;
    return -1;
}

bool ascii_whitespace(uint8_t character)
{
    return character == '\t' || character == '\n' || character == '\f' || character == '\r' ||
           character == ' ';
}

// The Infra "forgiving-base64 decode": false where it says failure, which the Python
// callback then reports as the DOMException it always raised.
bool forgiving_decode(const std::vector<uint8_t>& input, std::vector<uint8_t>* output)
{
    std::vector<uint8_t> data;
    data.reserve(input.size());
    for (uint8_t character : input)
        if (!ascii_whitespace(character)) data.push_back(character);
    if (data.size() % 4 == 0 && !data.empty() && data.back() == '=') {
        data.pop_back();
        if (!data.empty() && data.back() == '=') data.pop_back();
    }
    if (data.size() % 4 == 1) return false;
    output->clear();
    output->reserve(data.size() / 4 * 3 + 2);
    uint32_t buffer = 0;
    int bits = 0;
    for (uint8_t character : data) {
        const int8_t value = sextet(character);
        if (value < 0) return false;
        buffer = (buffer << 6) | static_cast<uint32_t>(value);
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            output->push_back(static_cast<uint8_t>((buffer >> bits) & 0xFF));
        }
    }
    return true;  // leftover bits are discarded, as the standard says
}

void encode_base64(const std::vector<uint8_t>& input, std::string* output)
{
    output->clear();
    output->reserve((input.size() + 2) / 3 * 4);
    size_t index = 0;
    for (; index + 3 <= input.size(); index += 3) {
        const uint32_t chunk = (uint32_t(input[index]) << 16) | (uint32_t(input[index + 1]) << 8) |
                               uint32_t(input[index + 2]);
        output->push_back(kAlphabet[(chunk >> 18) & 63]);
        output->push_back(kAlphabet[(chunk >> 12) & 63]);
        output->push_back(kAlphabet[(chunk >> 6) & 63]);
        output->push_back(kAlphabet[chunk & 63]);
    }
    const size_t rest = input.size() - index;
    if (rest == 1) {
        const uint32_t chunk = uint32_t(input[index]) << 16;
        output->push_back(kAlphabet[(chunk >> 18) & 63]);
        output->push_back(kAlphabet[(chunk >> 12) & 63]);
        output->append("==");
    } else if (rest == 2) {
        const uint32_t chunk = (uint32_t(input[index]) << 16) | (uint32_t(input[index + 1]) << 8);
        output->push_back(kAlphabet[(chunk >> 18) & 63]);
        output->push_back(kAlphabet[(chunk >> 12) & 63]);
        output->push_back(kAlphabet[(chunk >> 6) & 63]);
        output->push_back('=');
    }
}

// The argument as Latin-1 bytes, when it is a string whose code units all fit one.
// Anything else -- no argument, an object whose conversion runs script, a character
// above U+00FF -- is the Python callback's to convert or reject.
bool latin1_argument(const FunctionCallbackInfo<Value>& info, std::vector<uint8_t>* bytes)
{
    if (info.Length() < 1 || !info[0]->IsString()) return false;
    Local<String> text = info[0].As<String>();
    if (!text->ContainsOnlyOneByte()) return false;
    const int length = text->Length();
    bytes->resize(static_cast<size_t>(length));
    if (length > 0)
        text->WriteOneByte(info.GetIsolate(), 0, static_cast<uint32_t>(length), bytes->data());
    return true;
}

void native_atob(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    {
        HandleScope scope(isolate);
        Local<Context> current;
        std::vector<uint8_t> input, output;
        if (fast_path_open(isolate, &current) && latin1_argument(info, &input) &&
            forgiving_decode(input, &output)) {
            Local<String> result;
            if (String::NewFromOneByte(isolate, output.data(), NewStringType::kNormal,
                                       static_cast<int>(output.size())).ToLocal(&result)) {
                info.GetReturnValue().Set(result);
                return;
            }
            if (exception_pending(isolate)) return;
        }
    }
    CallbackBoundary<py_class_method_callback>::call(info);
}

void native_btoa(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    {
        HandleScope scope(isolate);
        Local<Context> current;
        std::vector<uint8_t> input;
        if (fast_path_open(isolate, &current) && latin1_argument(info, &input)) {
            std::string encoded;
            encode_base64(input, &encoded);
            Local<String> result;
            if (String::NewFromOneByte(isolate, reinterpret_cast<const uint8_t*>(encoded.data()),
                                       NewStringType::kNormal,
                                       static_cast<int>(encoded.size())).ToLocal(&result)) {
                info.GetReturnValue().Set(result);
                return;
            }
            if (exception_pending(isolate)) return;
        }
    }
    CallbackBoundary<py_class_method_callback>::call(info);
}

// ---------------------------------------------------------------- TextEncoder

// ``encode(input = "")``: a string or nothing.  Lone surrogates become U+FFFD, which
// is what the Python callback's USVString conversion does before it encodes.
void native_text_encode(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    {
        HandleScope scope(isolate);
        Local<Context> current;
        const bool empty = info.Length() < 1 || info[0]->IsUndefined();
        if (fast_path_open(isolate, &current) && (empty || info[0]->IsString())) {
            size_t length = 0;
            Local<String> text;
            if (!empty) {
                text = info[0].As<String>();
                length = text->Utf8Length(isolate);
            }
            Local<ArrayBuffer> buffer;
            if (ArrayBuffer::MaybeNew(isolate, length, BackingStoreInitializationMode::kUninitialized)
                    .ToLocal(&buffer)) {
                if (length > 0)
                    text->WriteUtf8(isolate, static_cast<char*>(buffer->Data()), length,
                                    String::WriteFlags::kReplaceInvalidUtf8);
                info.GetReturnValue().Set(Uint8Array::New(buffer, 0, length));
                return;
            }
            if (exception_pending(isolate)) return;
        }
    }
    CallbackBoundary<py_class_method_callback>::call(info);
}

// ---------------------------------------------------------------- [SameObject]

// The private property one getter's answer is kept under, named by its callback's
// serial so two getters, or one getter in two realms, never share it.
Local<Private> same_object_key(Isolate* isolate, uint64_t serial)
{
    const std::string name = "pyv8.same_object." + std::to_string(serial);
    Local<String> text;
    if (!String::NewFromUtf8(isolate, name.data(), NewStringType::kInternalized,
                             static_cast<int>(name.size())).ToLocal(&text))
        return Local<Private>();
    return Private::ForApi(isolate, text);
}

// A getter whose answer never changes for its receiver: kept on the receiver and handed
// back without asking Python again.  ``same_object`` is a ``[SameObject]`` member
// (``self.performance``, ``self.crypto``, ``crypto.subtle``) and keeps only an object;
// ``constant`` (``AudioContext.sampleRate``) keeps any value but ``undefined``.  Only a
// receiver of the running realm is answered this way -- another realm's reads go
// through the Python getter and whatever checks it makes.
template <bool objects_only>
void native_kept_get(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    Local<Context> current;
    Local<Private> key;
    Local<Object> receiver = info.This();
    auto* data = static_cast<IsolateState::CallbackData*>(v8_compat::external_value(info.Data()));
    if (data != nullptr && fast_path_open(isolate, &current)) {
        Local<Context> realm;
        if (receiver->GetCreationContext().ToLocal(&realm) && realm == current)
            // This CallbackData belongs to one installed getter. Its address names the
            // private slot, so two getters never share a cached answer.
            key = same_object_key(isolate, static_cast<uint64_t>(reinterpret_cast<uintptr_t>(data)));
    }
    auto keeps = [](Local<Value> value) {
        return objects_only ? value->IsObject() : !value->IsUndefined();
    };
    if (!key.IsEmpty()) {
        Local<Value> kept;
        if (!receiver->GetPrivate(current, key).ToLocal(&kept)) return;
        if (keeps(kept)) {
            info.GetReturnValue().Set(kept);
            return;
        }
    }
    CallbackBoundary<py_attribute_for_get>::call(info);
    if (key.IsEmpty() || exception_pending(isolate)) return;
    Local<Value> answer = info.GetReturnValue().Get();
    if (keeps(answer))
        (void)receiver->SetPrivate(current, key, answer);
}

// ---------------------------------------------------------------- crypto.subtle.digest

// The algorithm, when it is plainly named: a string, or an object whose own ``name`` is
// a data property holding one.  A getter, an inherited name, a non-ASCII name (whose
// upper-casing is Python's to do) or an unknown one is the Python callback's.
bool digest_algorithm(Isolate* isolate, Local<Context> context, Local<Value> value,
                      sha::Algorithm* algorithm)
{
    Local<String> name;
    if (value->IsString()) {
        name = value.As<String>();
    } else if (value->IsObject() && !value->IsProxy()) {
        Local<Object> options = value.As<Object>();
        Local<String> key = String::NewFromUtf8Literal(isolate, "name", NewStringType::kInternalized);
        Local<Value> descriptor;
        if (!options->GetOwnPropertyDescriptor(context, key).ToLocal(&descriptor) ||
            !descriptor->IsObject())
            return false;
        Local<Value> held;
        Local<String> value_key = String::NewFromUtf8Literal(isolate, "value", NewStringType::kInternalized);
        if (!descriptor.As<Object>()->Get(context, value_key).ToLocal(&held) || !held->IsString())
            return false;
        name = held.As<String>();
    } else {
        return false;
    }
    if (!name->ContainsOnlyOneByte() || name->Length() > 16) return false;
    uint8_t text[16];
    const int length = name->Length();
    name->WriteOneByte(isolate, 0, static_cast<uint32_t>(length), text);
    std::string upper;
    for (int index = 0; index < length; ++index) {
        const uint8_t character = text[index];
        if (character >= 0x80) return false;
        upper.push_back(static_cast<char>(character >= 'a' && character <= 'z' ? character - 32 : character));
    }
    if (upper == "SHA-1") *algorithm = sha::Algorithm::kSha1;
    else if (upper == "SHA-256") *algorithm = sha::Algorithm::kSha256;
    else if (upper == "SHA-384") *algorithm = sha::Algorithm::kSha384;
    else if (upper == "SHA-512") *algorithm = sha::Algorithm::kSha512;
    else return false;
    return true;
}

// The bytes of an ArrayBuffer or of a view on one.  A view on a SharedArrayBuffer is
// rejected by the Python callback, so it goes there.
bool digest_bytes(Local<Value> value, std::vector<uint8_t>* bytes)
{
    if (value->IsArrayBuffer()) {
        Local<ArrayBuffer> buffer = value.As<ArrayBuffer>();
        const auto* start = static_cast<const uint8_t*>(buffer->Data());
        bytes->assign(start, start + buffer->ByteLength());
        return true;
    }
    if (value->IsArrayBufferView()) {
        Local<ArrayBufferView> view = value.As<ArrayBufferView>();
        Local<Value> backing = view->Buffer();
        if (backing->IsSharedArrayBuffer()) return false;
        bytes->resize(view->ByteLength());
        if (!bytes->empty()) view->CopyContents(bytes->data(), bytes->size());
        return true;
    }
    return false;
}

// ``digest(algorithm, data)``: the Python callback hashes at once and hands back a
// promise already resolved with an ArrayBuffer; so does this.
void native_digest(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    {
        HandleScope scope(isolate);
        Local<Context> current;
        sha::Algorithm algorithm;
        std::vector<uint8_t> bytes;
        if (info.Length() >= 2 && fast_path_open(isolate, &current) &&
            same_realm_receiver(info, current) &&
            digest_algorithm(isolate, current, info[0], &algorithm) &&
            !exception_pending(isolate) && digest_bytes(info[1], &bytes)) {
            const std::vector<uint8_t> hash = sha::digest(algorithm, bytes.data(), bytes.size());
            Local<ArrayBuffer> buffer;
            Local<Promise::Resolver> resolver;
            if (ArrayBuffer::MaybeNew(isolate, hash.size(), BackingStoreInitializationMode::kUninitialized)
                    .ToLocal(&buffer) &&
                Promise::Resolver::New(current).ToLocal(&resolver)) {
                std::memcpy(buffer->Data(), hash.data(), hash.size());
                if (resolver->Resolve(current, buffer).FromMaybe(false)) {
                    info.GetReturnValue().Set(resolver->GetPromise());
                    return;
                }
            }
        }
        if (exception_pending(isolate)) return;
    }
    CallbackBoundary<py_class_method_callback>::call(info);
}

// ---------------------------------------------------------------- performance.now

// ``pyv8.ClockCell``: the two numbers ``performance.now()`` reads, kept where C++ can
// read them without the GIL.  ``foundation.clock.Clock`` stores its origin and
// resolution here, so a reset or a resolution change is seen at once by both sides.
struct ClockCell {
    PyObject_HEAD
    double origin;           // seconds on ``time.perf_counter``'s clock
    double resolution;       // milliseconds; 0 until the clock sets it
    long long origin_us;     // the same origin in microseconds
    long long resolution_us; // TimeClamper's resolution, in microseconds
    long long secret;        // TimeClamper's per-process secret
};

PyTypeObject* clock_cell_type = nullptr;

PyMemberDef clock_cell_members[] = {
    {"origin", Py_T_DOUBLE, offsetof(ClockCell, origin), 0, "origin, in perf_counter seconds"},
    {"resolution", Py_T_DOUBLE, offsetof(ClockCell, resolution), 0, "resolution, in milliseconds"},
    {"origin_us", Py_T_LONGLONG, offsetof(ClockCell, origin_us), 0, "origin, in perf_counter microseconds"},
    {"resolution_us", Py_T_LONGLONG, offsetof(ClockCell, resolution_us), 0, "resolution, in microseconds"},
    {"secret", Py_T_LONGLONG, offsetof(ClockCell, secret), 0, "TimeClamper secret"},
    {nullptr, 0, 0, 0, nullptr},
};

PyType_Slot clock_cell_slots[] = {
    {Py_tp_new, (void*)PyType_GenericNew},
    {Py_tp_members, clock_cell_members},
    {Py_tp_doc, (void*)"A document clock's origin and resolution, readable without the GIL."},
    {0, nullptr},
};

PyType_Spec clock_cell_spec = {
    "pyv8c.pyv8.ClockCell", sizeof(ClockCell), 0, Py_TPFLAGS_DEFAULT, clock_cell_slots,
};

// ``ticks * numer / denom`` the way CPython's _PyTime_MulDiv does it, so the
// nanoseconds below are the ones ``time.perf_counter`` derives from the same ticks.
int64_t mul_div(int64_t ticks, int64_t numer, int64_t denom)
{
    const int64_t whole = ticks / denom;
    const int64_t rest = ticks % denom;
    return whole * numer + rest * numer / denom;
}

// ``time.perf_counter()``: CPython's clock on each platform, converted as CPython
// converts it, so an origin Python read compares exactly with a reading taken here.
int64_t perf_counter_nanoseconds()
{
#if defined(__APPLE__)
    static const auto base = [] {
        mach_timebase_info_data_t info;
        mach_timebase_info(&info);
        const int64_t divisor = std::gcd<int64_t>(info.numer, info.denom);
        return std::pair<int64_t, int64_t>(info.numer / divisor, info.denom / divisor);
    }();
    return base.first == 1 && base.second == 1
        ? static_cast<int64_t>(mach_absolute_time())
        : mul_div(static_cast<int64_t>(mach_absolute_time()), base.first, base.second);
#elif defined(_WIN32)
    static const auto base = [] {
        LARGE_INTEGER frequency;
        QueryPerformanceFrequency(&frequency);
        const int64_t divisor = std::gcd<int64_t>(1000000000, frequency.QuadPart);
        return std::pair<int64_t, int64_t>(1000000000 / divisor, frequency.QuadPart / divisor);
    }();
    LARGE_INTEGER counter;
    QueryPerformanceCounter(&counter);
    return mul_div(counter.QuadPart, base.first, base.second);
#else
    timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return static_cast<int64_t>(now.tv_sec) * 1000000000 + now.tv_nsec;
#endif
}

double perf_counter_seconds()
{
    const int64_t ns = perf_counter_nanoseconds();
    // _PyTime_AsSecondsDouble
    return ns % 1000000000 == 0 ? static_cast<double>(ns / 1000000000)
                                : static_cast<double>(ns) / 1e9;
}

int64_t perf_counter_microseconds()
{
    return (perf_counter_nanoseconds() + 500) / 1000;
}

// Blink's TimeClamper (third_party/blink/renderer/core/timing/time_clamper.cc):
// an absolute monotonic time is rounded to *resolution* with a threshold drawn
// from a hash seeded with the renderer's secret.
uint64_t clamper_mix(uint64_t value)
{
    value ^= value >> 33;
    value *= uint64_t{0xFF51AFD7ED558CCD};
    value ^= value >> 33;
    value *= uint64_t{0xC4CEB9FE1A85EC53};
    value ^= value >> 33;
    return value;
}

int64_t clamp_time_microseconds(int64_t microseconds, uint64_t secret, int64_t resolution_us)
{
    const bool negative = microseconds < 0;
    if (negative)
        microseconds = -std::max(-std::numeric_limits<int64_t>::max(), microseconds);
    const int64_t lower = microseconds % 10000000000LL;
    int64_t upper = microseconds - lower;
    int64_t clamped = lower - lower % resolution_us;
    const uint64_t hash = clamper_mix(static_cast<uint64_t>(clamped) ^ secret);
    const uint64_t bits = (hash & 0x000FFFFFFFFFFFFFULL) | 0x3FF0000000000000ULL;
    double fraction;
    std::memcpy(&fraction, &bits, sizeof(fraction));
    fraction -= 1.0;
    const double threshold =
        static_cast<double>(clamped) + static_cast<double>(resolution_us) * fraction;
    if (static_cast<double>(lower) >= threshold)
        clamped += resolution_us;
    upper = std::min(upper, std::numeric_limits<int64_t>::max() - clamped);
    clamped += upper;
    return negative ? -clamped : clamped;
}

double clamped_milliseconds(int64_t microseconds, uint64_t secret, int64_t resolution_us)
{
    return static_cast<double>(clamp_time_microseconds(microseconds, secret, resolution_us)) / 1000.0;
}

Local<Private> clock_cell_key(Isolate* isolate)
{
    return Private::ForApi(isolate, String::NewFromUtf8Literal(isolate, "pyv8.clock_cell",
                                                               NewStringType::kInternalized));
}

bool same_realm_receiver(const FunctionCallbackInfo<Value>& info, Local<Context> current)
{
    Local<Context> realm;
    return info.This()->GetCreationContext().ToLocal(&realm) && realm == current;
}

// The slow path, with the GIL: the Python ``now`` answers, and the receiver's clock
// cell is kept on it so the next call need not come here.
void now_and_keep_clock(const FunctionCallbackInfo<Value>& info)
{
    py_class_method_callback(info);
    Isolate* isolate = info.GetIsolate();
    Local<Context> current;
    if (exception_pending(isolate) || !fast_path_open(isolate, &current) ||
        !same_realm_receiver(info, current))
        return;
    PyObject* receiver = py_class_receiver(info);
    if (receiver == nullptr || receiver == Py_None) {
        PyErr_Clear();
        return;
    }
    PyObject* cell = PyObject_CallMethod(receiver, "_native_clock_cell", nullptr);
    if (cell == nullptr) {
        PyErr_Clear();
        return;
    }
    // The cell lives as long as its realm's services, and the fast path only reads it
    // while that realm is active and is the receiver's own.
    if (PyObject_TypeCheck(cell, clock_cell_type)) {
        Local<Private> key = clock_cell_key(isolate);
        if (!key.IsEmpty())
            (void)info.This()->SetPrivate(current, key, v8_compat::external_new(isolate, cell));
    }
    Py_DECREF(cell);
}

void native_performance_now(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    {
        HandleScope scope(isolate);
        Local<Context> current;
        if (fast_path_open(isolate, &current) && same_realm_receiver(info, current)) {
            Local<Private> key = clock_cell_key(isolate);
            Local<Value> kept;
            if (!key.IsEmpty() && info.This()->GetPrivate(current, key).ToLocal(&kept) &&
                kept->IsExternal()) {
                const auto* cell = static_cast<const ClockCell*>(v8_compat::external_value(kept));
                if (cell->resolution_us > 0) {
                    // Clock.at: clamp both absolute times the way Blink does and
                    // subtract the two double millisecond readings.
                    const uint64_t secret = static_cast<uint64_t>(cell->secret);
                    const double elapsed =
                        clamped_milliseconds(perf_counter_microseconds(), secret, cell->resolution_us) -
                        clamped_milliseconds(static_cast<int64_t>(cell->origin_us), secret, cell->resolution_us);
                    info.GetReturnValue().Set(elapsed > 0 ? elapsed : 0.0);
                    return;
                }
            }
        }
    }
    CallbackBoundary<now_and_keep_clock>::call(info);
}

// ---------------------------------------------------------------- computed size named getter

// ``pyv8.GeometryStamp``: a document layout's live DocumentGeometry pointer and the
// Rust used-CSS function published with it.  Capture mutates this in place so a
// kept ComputedSizeCell never holds a stale snapshot pointer.
using pyv8c_used_css_fn = intptr_t (*)(const void*, uint64_t, const uint8_t*, size_t,
                                       uint8_t*, size_t);
using pyv8c_client_rect_fn = intptr_t (*)(const void*, uint64_t, double*);

struct GeometryStamp {
    PyObject_HEAD
    const void* geometry;
    PyObject* snapshot;
    pyv8c_used_css_fn lookup;
    pyv8c_client_rect_fn client_rect;
};

struct ComputedSizeCell {
    PyObject_HEAD
    PyObject* stamp;
    uint64_t key;
};

PyTypeObject* geometry_stamp_type = nullptr;
PyTypeObject* computed_size_cell_type = nullptr;

PyObject* geometry_stamp_new(PyTypeObject* type, PyObject* args, PyObject* kwds)
{
    if ((args != nullptr && PyTuple_Size(args) != 0) ||
        (kwds != nullptr && PyDict_Size(kwds) != 0)) {
        PyErr_SetString(PyExc_TypeError, "GeometryStamp() takes no arguments");
        return nullptr;
    }
    PyObject* object = PyType_GenericNew(type, args, kwds);
    if (object == nullptr) return nullptr;
    auto* self = reinterpret_cast<GeometryStamp*>(object);
    self->geometry = nullptr;
    self->snapshot = nullptr;
    self->lookup = nullptr;
    self->client_rect = nullptr;
    return object;
}

PyObject* geometry_stamp_publish(PyObject* object, PyObject* args)
{
    PyObject* geometry;
    PyObject* abi;
    PyObject* rect_abi = nullptr;
    if (!PyArg_ParseTuple(args, "OO|O:publish", &geometry, &abi, &rect_abi)) return nullptr;
    PyObject* pointer = PyObject_CallMethod(geometry, "native_ptr", nullptr);
    if (pointer == nullptr) return nullptr;
    void* geometry_ptr = PyLong_AsVoidPtr(pointer);
    Py_DECREF(pointer);
    if (geometry_ptr == nullptr && PyErr_Occurred()) return nullptr;
    void* abi_ptr = PyLong_AsVoidPtr(abi);
    if (abi_ptr == nullptr && PyErr_Occurred()) return nullptr;
    pyv8c_client_rect_fn rect_fn = nullptr;
    if (rect_abi != nullptr && rect_abi != Py_None) {
        void* rect_ptr = PyLong_AsVoidPtr(rect_abi);
        if (rect_ptr == nullptr && PyErr_Occurred()) return nullptr;
        rect_fn = reinterpret_cast<pyv8c_client_rect_fn>(rect_ptr);
    }
    auto* self = reinterpret_cast<GeometryStamp*>(object);
    Py_INCREF(geometry);
    PyObject* previous = self->snapshot;
    self->lookup = reinterpret_cast<pyv8c_used_css_fn>(abi_ptr);
    self->client_rect = rect_fn;
    self->geometry = geometry_ptr;
    self->snapshot = geometry;
    Py_XDECREF(previous);
    Py_RETURN_NONE;
}

PyObject* geometry_stamp_clear(PyObject* object, PyObject*)
{
    auto* self = reinterpret_cast<GeometryStamp*>(object);
    self->geometry = nullptr;
    self->lookup = nullptr;
    self->client_rect = nullptr;
    Py_CLEAR(self->snapshot);
    Py_RETURN_NONE;
}

void geometry_stamp_dealloc(PyObject* object)
{
    auto* self = reinterpret_cast<GeometryStamp*>(object);
    self->geometry = nullptr;
    self->lookup = nullptr;
    self->client_rect = nullptr;
    Py_CLEAR(self->snapshot);
    TP_FREE_ABI3(geometry_stamp_type, self);
}

PyObject* geometry_stamp_attach(PyObject* object, PyObject* args);

PyMethodDef geometry_stamp_methods[] = {
    {"publish", geometry_stamp_publish, METH_VARARGS,
     "Bind a DocumentGeometry and its used-CSS and client-rect C ABIs."},
    {"attach", geometry_stamp_attach, METH_VARARGS,
     "Bind a ComputedSizeCell onto an already-wrapped element's V8 object."},
    {"clear", geometry_stamp_clear, METH_NOARGS, "Drop the live geometry pointer."},
    {nullptr, nullptr, 0, nullptr},
};

PyType_Slot geometry_stamp_slots[] = {
    {Py_tp_new, (void*)geometry_stamp_new},
    {Py_tp_dealloc, (void*)geometry_stamp_dealloc},
    {Py_tp_methods, geometry_stamp_methods},
    {Py_tp_doc, (void*)"A live layout geometry pointer, readable without the GIL."},
    {0, nullptr},
};

PyType_Spec geometry_stamp_spec = {
    "pyv8c.pyv8.GeometryStamp", sizeof(GeometryStamp), 0, Py_TPFLAGS_DEFAULT,
    geometry_stamp_slots,
};

PyObject* computed_size_cell_new(PyTypeObject* type, PyObject* args, PyObject* kwds)
{
    PyObject* stamp;
    unsigned long long key;
    if (kwds != nullptr && PyDict_Size(kwds) != 0) {
        PyErr_SetString(PyExc_TypeError, "ComputedSizeCell() takes no keyword arguments");
        return nullptr;
    }
    if (!PyArg_ParseTuple(args, "O!K:ComputedSizeCell", geometry_stamp_type, &stamp, &key))
        return nullptr;
    PyObject* object = PyType_GenericNew(type, args, kwds);
    if (object == nullptr) return nullptr;
    auto* self = reinterpret_cast<ComputedSizeCell*>(object);
    Py_INCREF(stamp);
    self->stamp = stamp;
    self->key = key;
    return object;
}

void computed_size_cell_dealloc(PyObject* object)
{
    auto* self = reinterpret_cast<ComputedSizeCell*>(object);
    Py_CLEAR(self->stamp);
    TP_FREE_ABI3(computed_size_cell_type, self);
}

PyType_Slot computed_size_cell_slots[] = {
    {Py_tp_new, (void*)computed_size_cell_new},
    {Py_tp_dealloc, (void*)computed_size_cell_dealloc},
    {Py_tp_doc, (void*)"A computed style's layout key and GeometryStamp."},
    {0, nullptr},
};

PyType_Spec computed_size_cell_spec = {
    "pyv8c.pyv8.ComputedSizeCell", sizeof(ComputedSizeCell), 0, Py_TPFLAGS_DEFAULT,
    computed_size_cell_slots,
};

Local<Private> computed_size_cell_key(Isolate* isolate)
{
    return Private::ForApi(isolate, String::NewFromUtf8Literal(isolate, "pyv8.computed_size_cell",
                                                               NewStringType::kInternalized));
}

Local<Private> element_layout_cell_key(Isolate* isolate)
{
    return Private::ForApi(isolate, String::NewFromUtf8Literal(isolate, "pyv8.element_layout_cell",
                                                               NewStringType::kInternalized));
}

Local<Private> computed_style_element_key(Isolate* isolate)
{
    return Private::ForApi(isolate, String::NewFromUtf8Literal(isolate, "pyv8.computed_style_element",
                                                               NewStringType::kInternalized));
}

Local<Private> document_element_key(Isolate* isolate)
{
    return Private::ForApi(isolate, String::NewFromUtf8Literal(isolate, "pyv8.document_element",
                                                               NewStringType::kInternalized));
}

Local<Private> message_data_key(Isolate* isolate)
{
    return Private::ForApi(isolate, String::NewFromUtf8Literal(isolate, "pyv8.message_data",
                                                               NewStringType::kInternalized));
}

Local<Private> dom_rect_box_key(Isolate* isolate)
{
    return Private::ForApi(isolate, String::NewFromUtf8Literal(isolate, "pyv8.dom_rect_box",
                                                               NewStringType::kInternalized));
}

PyObject* geometry_stamp_attach(PyObject* /*object*/, PyObject* args)
{
    PyObject* element;
    PyObject* cell;
    if (!PyArg_ParseTuple(args, "OO:attach", &element, &cell)) return nullptr;
    if (!PyObject_TypeCheck(cell, computed_size_cell_type)) {
        PyErr_SetString(PyExc_TypeError, "attach() expects a ComputedSizeCell");
        return nullptr;
    }
    Isolate* isolate = Isolate::GetCurrent();
    if (isolate == nullptr) Py_RETURN_NONE;
    HandleScope scope(isolate);
    IsolateState* state = runtime_manager.find_isolate(isolate);
    if (state == nullptr) Py_RETURN_NONE;
    Local<Context> current = isolate->GetCurrentContext();
    if (current.IsEmpty()) Py_RETURN_NONE;
    context_c* ctx = context_from_v8(current);
    if (ctx == nullptr) Py_RETURN_NONE;
    Local<Object> wrapper = state->cached_js_object(ctx, element);
    if (wrapper.IsEmpty()) Py_RETURN_NONE;
    Local<Private> key = element_layout_cell_key(isolate);
    if (key.IsEmpty()) Py_RETURN_NONE;
    (void)wrapper->SetPrivate(current, key, v8_compat::external_new(isolate, cell));
    Py_RETURN_NONE;
}

Local<Object> native_new_instance(Isolate* isolate, Local<Context> current, const char* name)
{
    IsolateState* state = runtime_manager.find_isolate(isolate);
    PyObject* templ_obj = state == nullptr ? nullptr : state->native_class(name);
    if (templ_obj == nullptr) return Local<Object>();
    Local<FunctionTemplate> templ = reinterpret_cast<py_class*>(templ_obj)->templ.Get(isolate);
    Local<Object> object;
    if (templ.IsEmpty() || !templ->InstanceTemplate()->NewInstance(current).ToLocal(&object))
        return Local<Object>();
    return object;
}

bool is_computed_size_name(const uint8_t* text, size_t length)
{
    switch (length) {
        case 5:
            return std::memcmp(text, "width", 5) == 0;
        case 6:
            return std::memcmp(text, "height", 6) == 0;
        case 9:
            return std::memcmp(text, "blockSize", 9) == 0;
        case 10:
            return std::memcmp(text, "inlineSize", 10) == 0 ||
                   std::memcmp(text, "block-size", 10) == 0;
        case 11:
            return std::memcmp(text, "inline-size", 11) == 0;
        default:
            return false;
    }
}

// True when the interceptor answered (a hit, or a closed context that already threw).
bool try_computed_size(Local<Name> name, const PropertyCallbackInfo<Value>& info,
                       bool* size_name)
{
    *size_name = false;
    if (!name->IsString()) return false;
    Isolate* isolate = info.GetIsolate();
    Local<String> text = name.As<String>();
    if (!text->ContainsOnlyOneByte()) return false;
    const int length = text->Length();
    if (length < 5 || length > 11) return false;
    uint8_t bytes[12];
    text->WriteOneByte(isolate, 0, static_cast<uint32_t>(length), bytes);
    if (!is_computed_size_name(bytes, static_cast<size_t>(length))) return false;
    *size_name = true;
    Local<Context> current = isolate->GetCurrentContext();
    if (!context_check_callback(current)) return true;
    context_c* owner = context_from_v8(current);
    if (owner != nullptr && owner->trace && owner->trace_callback != nullptr) return false;
    Local<Private> key = computed_size_cell_key(isolate);
    Local<Value> kept;
    Local<Object> holder = v8_compat::callback_holder(info);
    if (key.IsEmpty() || !holder->GetPrivate(current, key).ToLocal(&kept) || !kept->IsExternal())
        return false;
    auto* cell = static_cast<ComputedSizeCell*>(v8_compat::external_value(kept));
    if (cell == nullptr || cell->stamp == nullptr) return false;
    auto* stamp = reinterpret_cast<GeometryStamp*>(cell->stamp);
    if (stamp->geometry == nullptr || stamp->lookup == nullptr) return false;
    uint8_t out[64];
    const intptr_t written = stamp->lookup(stamp->geometry, cell->key, bytes,
                                           static_cast<size_t>(length), out, sizeof(out));
    if (written <= 0) return false;
    Local<String> result;
    if (!String::NewFromOneByte(isolate, out, NewStringType::kNormal,
                                static_cast<int>(written)).ToLocal(&result))
        return false;
    info.GetReturnValue().Set(result);
    return true;
}

Intercepted named_getter_and_keep(Local<Name> js_name, const PropertyCallbackInfo<Value>& info)
{
    Intercepted result = named_getter(js_name, info);
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    Local<Context> current;
    if (exception_pending(isolate) || !fast_path_open(isolate, &current)) return result;
    PyObject* receiver = get_self(info);
    if (receiver == nullptr || receiver == Py_None) return result;
    PyObject* cell = PyObject_CallMethod(receiver, "_native_computed_cell", nullptr);
    if (cell == nullptr) {
        PyErr_Clear();
        return result;
    }
    if (PyObject_TypeCheck(cell, computed_size_cell_type)) {
        Local<Private> key = computed_size_cell_key(isolate);
        if (!key.IsEmpty())
            (void)v8_compat::callback_holder(info)->SetPrivate(
                current, key, v8_compat::external_new(isolate, cell));
    }
    Py_DECREF(cell);
    return result;
}

void native_computed_style(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    Local<Context> current;
    if (fast_path_open(isolate, &current) && same_realm_receiver(info, current) &&
        info.Length() >= 1 && info[0]->IsObject()) {
        Local<Object> element = info[0].As<Object>();
        Local<Private> layout_key = element_layout_cell_key(isolate);
        Local<Value> cell_val;
        if (!layout_key.IsEmpty() &&
            element->GetPrivate(current, layout_key).ToLocal(&cell_val) &&
            cell_val->IsExternal()) {
            auto* cell = static_cast<ComputedSizeCell*>(v8_compat::external_value(cell_val));
            if (cell != nullptr && cell->stamp != nullptr) {
                auto* stamp = reinterpret_cast<GeometryStamp*>(cell->stamp);
                if (stamp->geometry != nullptr && stamp->lookup != nullptr) {
                    Local<Object> decl = native_new_instance(isolate, current,
                                                             "CSSStyleDeclaration");
                    if (!decl.IsEmpty()) {
                        Local<Private> cell_key = computed_size_cell_key(isolate);
                        Local<Private> element_key = computed_style_element_key(isolate);
                        if (!cell_key.IsEmpty())
                            (void)decl->SetPrivate(current, cell_key, cell_val);
                        if (!element_key.IsEmpty())
                            (void)decl->SetPrivate(current, element_key, element);
                        info.GetReturnValue().Set(decl);
                        return;
                    }
                    if (exception_pending(isolate)) return;
                }
            }
        }
    }
    CallbackBoundary<py_class_method_callback>::call(info);
}

void native_document_element(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    Local<Context> current;
    Local<Object> receiver = info.This();
    Local<Private> key;
    if (fast_path_open(isolate, &current) && same_realm_receiver(info, current))
        key = document_element_key(isolate);
    if (!key.IsEmpty()) {
        Local<Value> kept;
        if (!receiver->GetPrivate(current, key).ToLocal(&kept)) return;
        if (kept->IsObject()) {
            info.GetReturnValue().Set(kept);
            return;
        }
    }
    CallbackBoundary<py_attribute_for_get>::call(info);
    if (key.IsEmpty() || exception_pending(isolate)) return;
    Local<Value> answer = info.GetReturnValue().Get();
    if (answer->IsObject())
        (void)receiver->SetPrivate(current, key, answer);
}

void native_message_data(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    Local<Context> current;
    Local<Private> key;
    Local<Object> receiver = info.This();
    if (fast_path_open(isolate, &current))
        key = message_data_key(isolate);
    if (!key.IsEmpty()) {
        Local<Value> kept;
        if (receiver->GetPrivate(current, key).ToLocal(&kept) && !kept->IsUndefined()) {
            info.GetReturnValue().Set(kept);
            return;
        }
    }
    CallbackBoundary<py_attribute_for_get>::call(info);
    if (key.IsEmpty() || exception_pending(isolate)) return;
    Local<Value> answer = info.GetReturnValue().Get();
    // Undefined is the empty private, so a real undefined payload stays on the
    // Python getter. Every other payload, including null, is the same value twice.
    if (!answer->IsUndefined())
        (void)receiver->SetPrivate(current, key, answer);
}

void native_client_rect(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    Local<Context> current;
    if (fast_path_open(isolate, &current) && same_realm_receiver(info, current)) {
        Local<Object> element = info.This();
        Local<Private> layout_key = element_layout_cell_key(isolate);
        Local<Value> cell_val;
        if (!layout_key.IsEmpty() &&
            element->GetPrivate(current, layout_key).ToLocal(&cell_val) &&
            cell_val->IsExternal()) {
            auto* cell = static_cast<ComputedSizeCell*>(v8_compat::external_value(cell_val));
            if (cell != nullptr && cell->stamp != nullptr) {
                auto* stamp = reinterpret_cast<GeometryStamp*>(cell->stamp);
                double box[4];
                if (stamp->geometry != nullptr && stamp->client_rect != nullptr &&
                    stamp->client_rect(stamp->geometry, cell->key, box) == 1) {
                    Local<Object> rect = native_new_instance(isolate, current, "DOMRect");
                    if (!rect.IsEmpty()) {
                        Local<Array> stored = Array::New(isolate, 4);
                        for (int index = 0; index < 4; ++index)
                            (void)stored->Set(current, static_cast<uint32_t>(index),
                                              Number::New(isolate, box[index]));
                        Local<Private> key = dom_rect_box_key(isolate);
                        if (!key.IsEmpty())
                            (void)rect->SetPrivate(current, key, stored);
                        info.GetReturnValue().Set(rect);
                        return;
                    }
                    if (exception_pending(isolate)) return;
                }
            }
        }
    }
    CallbackBoundary<py_class_method_callback>::call(info);
}

enum RectEdge { kRectX, kRectY, kRectWidth, kRectHeight, kRectTop, kRectRight, kRectBottom, kRectLeft };

bool native_rect_box(const FunctionCallbackInfo<Value>& info, double box[4])
{
    Isolate* isolate = info.GetIsolate();
    Local<Context> current;
    if (!fast_path_open(isolate, &current)) return false;
    Local<Object> holder = info.This();
    if (holder->InternalFieldCount() == OBJECT_INTERNAL_FIELDS) {
        IsolateState* state = runtime_manager.find_isolate(isolate);
        if (state != nullptr &&
            holder->GetInternalField(PYTHON_MAGIC_FIELD) ==
                state->v8_string(V8StringId::PythonObjectMagic))
            return false;
    }
    Local<Private> key = dom_rect_box_key(isolate);
    Local<Value> stored;
    if (key.IsEmpty() || !holder->GetPrivate(current, key).ToLocal(&stored) || !stored->IsArray())
        return false;
    Local<Array> values = stored.As<Array>();
    if (values->Length() != 4) return false;
    for (uint32_t index = 0; index < 4; ++index) {
        Local<Value> item;
        if (!values->Get(current, index).ToLocal(&item) || !item->IsNumber()) return false;
        box[index] = item.As<Number>()->Value();
    }
    return true;
}

template <RectEdge edge>
void native_rect_get(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    double box[4];
    if (native_rect_box(info, box)) {
        double value = 0;
        switch (edge) {
            case kRectX:
            case kRectLeft:
                value = box[0];
                break;
            case kRectY:
            case kRectTop:
                value = box[1];
                break;
            case kRectWidth:
                value = box[2];
                break;
            case kRectHeight:
                value = box[3];
                break;
            case kRectRight:
                value = box[0] + box[2];
                break;
            case kRectBottom:
                value = box[1] + box[3];
                break;
        }
        info.GetReturnValue().Set(value);
        return;
    }
    CallbackBoundary<py_attribute_for_get>::call(info);
}

bool attach_style_facade(Local<Object> holder, Local<Context> context)
{
    Isolate* isolate = v8_compat::context_isolate(context);
    Local<Private> key = computed_style_element_key(isolate);
    Local<Value> element_val;
    if (key.IsEmpty() || !holder->GetPrivate(context, key).ToLocal(&element_val) ||
        !element_val->IsObject())
        return false;
    Local<Object> element = element_val.As<Object>();
    if (element->InternalFieldCount() != OBJECT_INTERNAL_FIELDS) return false;
    PyObject* py_element = IsolateState::python_object(element);
    if (py_element == nullptr) {
        PyErr_Clear();
        return false;
    }
    IsolateState* state = runtime_manager.find_isolate(isolate);
    PyObject* templ_obj = state == nullptr ? nullptr : state->native_class("CSSStyleDeclaration");
    if (templ_obj == nullptr) return false;
    PyObject* py_cls = reinterpret_cast<py_class*>(templ_obj)->cls;
    if (py_cls == nullptr) return false;
    PyObject* facade = PyObject_CallMethod(py_cls, "_facade_for_native", "O", py_element);
    if (facade == nullptr) {
        PyErr_Clear();
        return false;
    }
    const bool ok = py_class_init_js_object(holder, facade, context, true);
    Py_DECREF(facade);
    if (!ok) PyErr_Clear();
    return ok;
}

bool attach_rect_facade(Local<Object> holder, Local<Context> context)
{
    Isolate* isolate = v8_compat::context_isolate(context);
    Local<Private> key = dom_rect_box_key(isolate);
    Local<Value> stored;
    if (key.IsEmpty() || !holder->GetPrivate(context, key).ToLocal(&stored) || !stored->IsArray())
        return false;
    Local<Array> values = stored.As<Array>();
    if (values->Length() != 4) return false;
    double box[4];
    for (uint32_t index = 0; index < 4; ++index) {
        Local<Value> item;
        if (!values->Get(context, index).ToLocal(&item) || !item->IsNumber()) return false;
        box[index] = item.As<Number>()->Value();
    }
    IsolateState* state = runtime_manager.find_isolate(isolate);
    PyObject* templ_obj = state == nullptr ? nullptr : state->native_class("DOMRect");
    if (templ_obj == nullptr) return false;
    PyObject* py_cls = reinterpret_cast<py_class*>(templ_obj)->cls;
    if (py_cls == nullptr) return false;
    PyObject* facade = PyObject_CallMethod(py_cls, "_facade_for_native", "dddd",
                                           box[0], box[1], box[2], box[3]);
    if (facade == nullptr) {
        PyErr_Clear();
        return false;
    }
    const bool ok = py_class_init_js_object(holder, facade, context, true);
    Py_DECREF(facade);
    if (!ok) PyErr_Clear();
    return ok;
}

// ---------------------------------------------------------------- plain postMessage

// A posted message whose payload has no host object and no transfer list.
// The clone runs in the sender's isolate without the GIL. Delivery is a C
// callback on the receiver's task queue: it deserializes there, then builds
// the same MessageEvent the Python path would. Anything else (a transfer, an
// options dictionary, a Blob, a traced realm) stays on the Python callback.
constexpr const char* kPostedMessage = "pyv8.posted_message";

enum class OriginMode { Same, Any };

struct PostedMessage {
    PyObject* target = nullptr;
    PyObject* source = nullptr;
    PyObject* expected = nullptr;
    PyObject* origin_text = nullptr;
    int worker = 0;
    std::vector<uint8_t> bytes;

    ~PostedMessage()
    {
        Py_XDECREF(target);
        Py_XDECREF(source);
        Py_XDECREF(expected);
        Py_XDECREF(origin_text);
    }
};

struct PostImports {
    PyObject* posted = nullptr;
    PyObject* serialize_origin = nullptr;
    PyObject* serializer = nullptr;
    PyObject* message_event = nullptr;

    bool ready()
    {
        if (posted != nullptr) return true;
        PyObject* tasks = PyImport_ImportModule("pyv8c.foundation.tasks");
        PyObject* urls = PyImport_ImportModule("pyv8c.foundation.urls");
        PyObject* pyv8 = PyImport_ImportModule("pyv8c.pyv8");
        PyObject* events = PyImport_ImportModule("pyv8c.web.fetch.events");
        if (tasks == nullptr || urls == nullptr || pyv8 == nullptr || events == nullptr) {
            Py_XDECREF(tasks);
            Py_XDECREF(urls);
            Py_XDECREF(pyv8);
            Py_XDECREF(events);
            return false;
        }
        PyObject* source = PyObject_GetAttrString(tasks, "TaskSource");
        posted = source == nullptr ? nullptr : PyObject_GetAttrString(source, "POSTED_MESSAGE");
        serialize_origin = PyObject_GetAttrString(urls, "serialize_origin");
        serializer = PyObject_GetAttrString(pyv8, "Serializer");
        message_event = PyObject_GetAttrString(events, "MessageEvent");
        Py_XDECREF(source);
        Py_DECREF(tasks);
        Py_DECREF(urls);
        Py_DECREF(pyv8);
        Py_DECREF(events);
        if (posted == nullptr || serialize_origin == nullptr || serializer == nullptr ||
            message_event == nullptr) {
            PyErr_Clear();
            Py_XDECREF(posted);
            Py_XDECREF(serialize_origin);
            Py_XDECREF(serializer);
            Py_XDECREF(message_event);
            posted = serialize_origin = serializer = message_event = nullptr;
            return false;
        }
        return true;
    }
};

PostImports& post_imports()
{
    static PostImports imports;
    return imports;
}

bool embedder_host(Isolate* isolate, Local<Object> object)
{
    if (object->InternalFieldCount() != OBJECT_INTERNAL_FIELDS) return false;
    IsolateState* state = runtime_manager.find_isolate(isolate);
    if (state == nullptr) return false;
    return object->GetInternalField(PYTHON_MAGIC_FIELD) ==
           state->v8_string(V8StringId::PythonObjectMagic);
}

class PlainCloneDelegate : public ValueSerializer::Delegate {
public:
    explicit PlainCloneDelegate(Isolate* isolate) : isolate_(isolate) {}

    void ThrowDataCloneError(Local<String> message) override
    {
        isolate_->ThrowException(Exception::Error(message));
    }

    bool HasCustomHostObject(Isolate*) override { return true; }

    Maybe<bool> IsHostObject(Isolate* isolate, Local<Object> object) override
    {
        if (!embedder_host(isolate, object)) return Just(false);
        isolate->ThrowException(Exception::Error(
            String::NewFromUtf8Literal(isolate, "host object")));
        return Nothing<bool>();
    }

    Maybe<bool> WriteHostObject(Isolate* isolate, Local<Object>) override
    {
        isolate->ThrowException(Exception::Error(
            String::NewFromUtf8Literal(isolate, "host object")));
        return Nothing<bool>();
    }

private:
    Isolate* isolate_;
};

bool one_byte_equals(Isolate* isolate, Local<Value> value, const char* text)
{
    if (!value->IsString()) return false;
    Local<String> chars = value.As<String>();
    if (!chars->ContainsOnlyOneByte()) return false;
    const int length = chars->Length();
    const int expect = static_cast<int>(std::strlen(text));
    if (length != expect || length > 8) return false;
    uint8_t bytes[8];
    chars->WriteOneByte(isolate, 0, static_cast<uint32_t>(length), bytes);
    return std::memcmp(bytes, text, static_cast<size_t>(length)) == 0;
}

bool empty_transfer(Local<Value> value)
{
    return value->IsArray() && !value->IsProxy() && value.As<Array>()->Length() == 0;
}

bool window_message_shape(const FunctionCallbackInfo<Value>& info, OriginMode* mode)
{
    if (info.Length() < 1) return false;
    *mode = OriginMode::Same;
    if (info.Length() >= 2) {
        Local<Value> second = info[1];
        if (second->IsNull() || second->IsUndefined())
            *mode = OriginMode::Same;
        else if (one_byte_equals(info.GetIsolate(), second, "*"))
            *mode = OriginMode::Any;
        else if (one_byte_equals(info.GetIsolate(), second, "/"))
            *mode = OriginMode::Same;
        else
            return false;
    }
    if (info.Length() >= 3) {
        Local<Value> third = info[2];
        if (!third->IsUndefined() && !empty_transfer(third)) return false;
    }
    return true;
}

bool worker_message_shape(const FunctionCallbackInfo<Value>& info)
{
    if (info.Length() < 1) return false;
    if (info.Length() < 2) return true;
    Local<Value> second = info[1];
    return second->IsNull() || second->IsUndefined() || empty_transfer(second);
}

bool serialize_plain(Isolate* isolate, Local<Context> context, Local<Value> value,
                     std::vector<uint8_t>* bytes)
{
    TryCatch caught(isolate);
    PlainCloneDelegate delegate(isolate);
    ValueSerializer serializer(isolate, &delegate);
    serializer.WriteHeader();
    Maybe<bool> written = serializer.WriteValue(context, value);
    if (caught.HasCaught() || written.IsNothing() || !written.FromJust()) return false;
    std::pair<uint8_t*, size_t> released = serializer.Release();
    bytes->assign(released.first, released.first + released.second);
    delete[] released.first;
    return true;
}

// Steals *value*. A null value is a failure and is not decref'd.
bool put_item(PyObject* mapping, const char* key, PyObject* value)
{
    if (value == nullptr) return false;
    if (mapping == nullptr) {
        Py_DECREF(value);
        return false;
    }
    const int rc = PyDict_SetItemString(mapping, key, value);
    Py_DECREF(value);
    return rc >= 0;
}

PyObject* deliver_posted_message(PyObject* self, PyObject*)
{
    auto* message = static_cast<PostedMessage*>(PyCapsule_GetPointer(self, kPostedMessage));
    if (message == nullptr) return nullptr;
    if (!message->worker) {
        PyObject* closed = PyObject_CallMethod(message->target, "get_closed", nullptr);
        if (closed == nullptr) return nullptr;
        const int is_closed = PyObject_IsTrue(closed);
        Py_DECREF(closed);
        if (is_closed < 0) return nullptr;
        if (is_closed) Py_RETURN_NONE;
        if (message->expected != Py_None) {
            PyObject* origin = PyObject_GetAttrString(message->target, "_origin");
            if (origin == nullptr) return nullptr;
            const int same = PyObject_RichCompareBool(message->expected, origin, Py_EQ);
            Py_DECREF(origin);
            if (same < 0) return nullptr;
            if (!same) Py_RETURN_NONE;
        }
    } else if (PyObject_HasAttrString(message->target, "_terminated")) {
        PyObject* terminated = PyObject_GetAttrString(message->target, "_terminated");
        if (terminated == nullptr) return nullptr;
        const int stopped = PyObject_IsTrue(terminated);
        Py_DECREF(terminated);
        if (stopped < 0) return nullptr;
        if (stopped) Py_RETURN_NONE;
    }

    PyObject* services = PyObject_GetAttrString(message->target, "_services");
    if (services == nullptr) return nullptr;
    PyObject* realm = PyObject_GetAttrString(services, "realm_services");
    Py_DECREF(services);
    if (realm == nullptr) return nullptr;
    PyObject* context = PyObject_GetAttrString(realm, "v8_context");
    if (context == nullptr) {
        Py_DECREF(realm);
        return nullptr;
    }
    PyObject* loaded = PyObject_CallMethod(realm, "materialize_interface", "s", "MessageEvent");
    Py_DECREF(realm);
    if (loaded == nullptr) {
        Py_DECREF(context);
        return nullptr;
    }
    Py_DECREF(loaded);

    PostImports& imports = post_imports();
    PyObject* reader = PyObject_CallFunctionObjArgs(imports.serializer, context, nullptr);
    Py_DECREF(context);
    if (reader == nullptr) return nullptr;
    PyObject* payload = PyBytes_FromStringAndSize(
        reinterpret_cast<const char*>(message->bytes.data()),
        static_cast<Py_ssize_t>(message->bytes.size()));
    if (payload == nullptr) {
        Py_DECREF(reader);
        return nullptr;
    }
    PyObject* value = PyObject_CallMethod(reader, "deserialize", "O", payload);
    Py_DECREF(payload);
    Py_DECREF(reader);
    if (value == nullptr) return nullptr;

    PyObject* init = PyDict_New();
    if (init == nullptr) {
        Py_DECREF(value);
        return nullptr;
    }
    if (!put_item(init, "data", value) ||
        !put_item(init, "origin", Py_NewRef(message->origin_text)) ||
        !put_item(init, "isTrusted", Py_NewRef(Py_True))) {
        Py_DECREF(init);
        return nullptr;
    }
    PyObject* kwargs = nullptr;
    PyObject* ports = PyList_New(0);
    if (!message->worker) {
        PyObject* view = PyObject_CallMethod(message->target, "_view", "O", message->source);
        if (ports == nullptr || view == nullptr) {
            Py_XDECREF(ports);
            Py_XDECREF(view);
            Py_DECREF(init);
            return nullptr;
        }
        const bool stored = put_item(init, "ports", ports) && put_item(init, "source", view);
        if (!stored) {
            Py_DECREF(init);
            return nullptr;
        }
    } else {
        PyObject* services_kw = PyObject_GetAttrString(message->target, "_services");
        kwargs = PyDict_New();
        if (ports == nullptr || services_kw == nullptr || kwargs == nullptr) {
            Py_XDECREF(ports);
            Py_XDECREF(services_kw);
            Py_XDECREF(kwargs);
            Py_DECREF(init);
            return nullptr;
        }
        if (!put_item(init, "ports", ports) ||
            PyDict_SetItemString(kwargs, "services", services_kw) < 0) {
            Py_DECREF(services_kw);
            Py_DECREF(kwargs);
            Py_DECREF(init);
            return nullptr;
        }
        Py_DECREF(services_kw);
    }
    PyObject* event_type = PyUnicode_FromString("message");
    PyObject* args = PyTuple_Pack(2, event_type, init);
    Py_DECREF(event_type);
    Py_DECREF(init);
    if (args == nullptr) {
        Py_XDECREF(kwargs);
        return nullptr;
    }
    PyObject* event = PyObject_Call(imports.message_event, args, kwargs);
    Py_DECREF(args);
    Py_XDECREF(kwargs);
    if (event == nullptr) return nullptr;
    PyObject* dispatched = PyObject_CallMethod(message->target, "_dispatch_event", "O", event);
    Py_DECREF(event);
    if (dispatched == nullptr) return nullptr;
    Py_DECREF(dispatched);
    Py_RETURN_NONE;
}

PyMethodDef kDeliverPostedMessage = {
    "deliver_posted_message", deliver_posted_message, METH_NOARGS,
    "deliver one plain postMessage",
};

void destroy_posted_message(PyObject* capsule)
{
    delete static_cast<PostedMessage*>(PyCapsule_GetPointer(capsule, kPostedMessage));
}

// True when the task is queued. *consumed* is set once *message* is owned by
// the capsule, including when queueing then fails and the capsule is dropped.
bool enqueue_posted_message(PyObject* target, PostedMessage* message, const char* label,
                            bool* consumed)
{
    *consumed = false;
    PostImports& imports = post_imports();
    if (!imports.ready()) return false;
    PyObject* task_services = nullptr;
    if (message->worker) {
        PyObject* runtime = PyObject_GetAttrString(target, "_runtime");
        if (runtime == nullptr) return false;
        PyObject* page_services = PyObject_GetAttrString(runtime, "services");
        PyObject* owner = PyObject_GetAttrString(runtime, "owner");
        Py_DECREF(runtime);
        if (page_services == nullptr || owner == nullptr) {
            Py_XDECREF(page_services);
            Py_XDECREF(owner);
            return false;
        }
        const int receives = PyObject_HasAttrString(owner, "_receive_message");
        if (receives <= 0) {
            Py_DECREF(page_services);
            Py_DECREF(owner);
            if (receives < 0) return false;
            PyErr_Clear();
            return false;
        }
        Py_DECREF(message->target);
        message->target = owner;
        task_services = PyObject_GetAttrString(page_services, "task_services");
        Py_DECREF(page_services);
    } else {
        PyObject* page_services = PyObject_GetAttrString(target, "_services");
        if (page_services == nullptr) return false;
        task_services = PyObject_GetAttrString(page_services, "task_services");
        Py_DECREF(page_services);
    }
    if (task_services == nullptr) return false;

    PyObject* capsule = PyCapsule_New(message, kPostedMessage, destroy_posted_message);
    if (capsule == nullptr) {
        Py_DECREF(task_services);
        return false;
    }
    *consumed = true;
    PyObject* callback = PyCFunction_New(&kDeliverPostedMessage, capsule);
    Py_DECREF(capsule);
    if (callback == nullptr) {
        Py_DECREF(task_services);
        return false;
    }
    PyObject* args = PyTuple_Pack(2, callback, imports.posted);
    Py_DECREF(callback);
    PyObject* text = PyUnicode_FromString(label);
    PyObject* kwargs = PyDict_New();
    if (args == nullptr || text == nullptr || kwargs == nullptr ||
        PyDict_SetItemString(kwargs, "label", text) < 0 ||
        PyDict_SetItemString(kwargs, "document_bound", Py_True) < 0) {
        Py_XDECREF(args);
        Py_XDECREF(text);
        Py_XDECREF(kwargs);
        Py_DECREF(task_services);
        return false;
    }
    Py_DECREF(text);
    PyObject* method = PyObject_GetAttrString(task_services, "post_task");
    Py_DECREF(task_services);
    if (method == nullptr) {
        Py_DECREF(args);
        Py_DECREF(kwargs);
        return false;
    }
    PyObject* ticket = PyObject_Call(method, args, kwargs);
    Py_DECREF(method);
    Py_DECREF(args);
    Py_DECREF(kwargs);
    if (ticket == nullptr) return false;
    Py_DECREF(ticket);
    return true;
}

void drop_unsent(PostedMessage* message)
{
    PyObject *type, *value, *traceback;
    PyErr_Fetch(&type, &value, &traceback);
    delete message;
    PyErr_Restore(type, value, traceback);
}

bool queue_window_message(const FunctionCallbackInfo<Value>& info, OriginMode mode,
                          const std::vector<uint8_t>& bytes)
{
    PyObject* target = get_self(info);
    if (target == nullptr || target == Py_None) return false;
    PyObject* cls = PyObject_Type(target);
    PyObject* source = cls == nullptr ? nullptr
                                      : PyObject_CallMethod(cls, "_calling_window", "O", target);
    Py_XDECREF(cls);
    if (source == nullptr) return false;
    if (source == Py_None) {
        Py_DECREF(source);
        source = Py_NewRef(target);
    }
    auto* message = new PostedMessage();
    message->target = Py_NewRef(target);
    message->source = source;
    if (mode == OriginMode::Same) {
        message->expected = PyObject_GetAttrString(source, "_origin");
        if (message->expected == nullptr) {
            delete message;
            return false;
        }
    } else {
        message->expected = Py_NewRef(Py_None);
    }
    if (!post_imports().ready()) {
        delete message;
        return false;
    }
    PyObject* origin = PyObject_GetAttrString(source, "_origin");
    if (origin == nullptr) {
        delete message;
        return false;
    }
    message->origin_text = PyObject_CallFunctionObjArgs(
        post_imports().serialize_origin, origin, nullptr);
    Py_DECREF(origin);
    if (message->origin_text == nullptr) {
        delete message;
        return false;
    }
    message->bytes = bytes;
    bool consumed = false;
    const bool queued = enqueue_posted_message(target, message, "Window.postMessage", &consumed);
    if (!queued && !consumed) drop_unsent(message);
    return queued;
}

bool queue_worker_message(const FunctionCallbackInfo<Value>& info,
                          const std::vector<uint8_t>& bytes)
{
    PyObject* scope = get_self(info);
    if (scope == nullptr || scope == Py_None) return false;
    auto* message = new PostedMessage();
    message->worker = 1;
    message->target = Py_NewRef(scope);
    message->source = Py_NewRef(Py_None);
    message->expected = Py_NewRef(Py_None);
    message->origin_text = PyUnicode_FromString("");
    message->bytes = bytes;
    if (message->origin_text == nullptr) {
        delete message;
        return false;
    }
    bool consumed = false;
    const bool queued = enqueue_posted_message(scope, message, "Worker message to parent", &consumed);
    if (!queued && !consumed) drop_unsent(message);
    return queued;
}

void native_window_post_message(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    Local<Context> current;
    OriginMode mode = OriginMode::Same;
    std::vector<uint8_t> bytes;
    if (fast_path_open(isolate, &current) && !exception_pending(isolate) &&
        window_message_shape(info, &mode) &&
        serialize_plain(isolate, current, info[0], &bytes)) {
        bool queued = false;
        {
            GILAcquireScope gil;
            queued = queue_window_message(info, mode, bytes);
            if (!queued && PyErr_Occurred()) {
                PyErr_Clear();
                isolate->ThrowException(Exception::Error(String::NewFromUtf8Literal(
                    isolate, "Failed to execute 'postMessage' on 'Window'.")));
                return;
            }
        }
        if (queued) return;
    }
    CallbackBoundary<py_class_method_callback>::call(info);
}

void native_worker_post_message(const FunctionCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    Local<Context> current;
    std::vector<uint8_t> bytes;
    if (fast_path_open(isolate, &current) && !exception_pending(isolate) &&
        worker_message_shape(info) &&
        serialize_plain(isolate, current, info[0], &bytes)) {
        bool queued = false;
        {
            GILAcquireScope gil;
            queued = queue_worker_message(info, bytes);
            if (!queued && PyErr_Occurred()) {
                PyErr_Clear();
                isolate->ThrowException(Exception::Error(String::NewFromUtf8Literal(
                    isolate, "Failed to execute 'postMessage' on 'WorkerGlobalScope'.")));
                return;
            }
        }
        if (queued) return;
    }
    CallbackBoundary<py_class_method_callback>::call(info);
}

// ---------------------------------------------------------------- lookup

struct Variant {
    const char* name;
    FunctionCallback callback;
};

constexpr Variant kOperations[] = {
    {"atob", native_atob},
    {"btoa", native_btoa},
    {"text_encode", native_text_encode},
    {"performance_now", native_performance_now},
    {"digest", native_digest},
    {"computed_style", native_computed_style},
    {"client_rect", native_client_rect},
    {"post_message", native_window_post_message},
    {"worker_post_message", native_worker_post_message},
};

constexpr Variant kGetters[] = {
    {"same_object", native_kept_get<true>},
    {"constant", native_kept_get<false>},
    {"document_element", native_document_element},
    {"message_data", native_message_data},
    {"rect_x", native_rect_get<kRectX>},
    {"rect_y", native_rect_get<kRectY>},
    {"rect_width", native_rect_get<kRectWidth>},
    {"rect_height", native_rect_get<kRectHeight>},
    {"rect_top", native_rect_get<kRectTop>},
    {"rect_right", native_rect_get<kRectRight>},
    {"rect_bottom", native_rect_get<kRectBottom>},
    {"rect_left", native_rect_get<kRectLeft>},
};

template <size_t N>
FunctionCallback lookup(PyObject* callable, const Variant (&table)[N])
{
    // ``PYV8_NATIVE_MEMBERS=0`` installs every member through Python, as before.
    if (callable == nullptr || native_members_disabled()) return nullptr;
    PyObject* flag = PyObject_GetAttrString(callable, "__v8_native__");
    if (flag == nullptr) {
        PyErr_Clear();
        return nullptr;
    }
    FunctionCallback found = nullptr;
    const char* name = PyUnicode_Check(flag) ? PyUnicode_AsUTF8_abi3(flag) : nullptr;
    if (name == nullptr)
        PyErr_Clear();
    else
        for (const Variant& variant : table)
            if (std::string(name) == variant.name) found = variant.callback;
    Py_DECREF(flag);
    return found;
}

}  // namespace

Intercepted native_named_getter(Local<Name> name, const PropertyCallbackInfo<Value>& info)
{
    Isolate* isolate = info.GetIsolate();
    HandleScope scope(isolate);
    if (!native_members_disabled()) {
        bool size_name = false;
        if (try_computed_size(name, info, &size_name)) return Intercepted::kYes;
        if (size_name) return CallbackBoundary<named_getter_and_keep>::call(name, info);
    }
    return CallbackBoundary<named_getter>::call(name, info);
}

int native_members_init(PyObject* module)
{
    clock_cell_type = (PyTypeObject*)PyType_FromSpec(&clock_cell_spec);
    if (clock_cell_type == nullptr) return -1;
    Py_INCREF((PyObject*)clock_cell_type);
    if (PyModule_AddObject(module, "ClockCell", (PyObject*)clock_cell_type) < 0) {
        Py_DECREF((PyObject*)clock_cell_type);
        return -1;
    }
    geometry_stamp_type = (PyTypeObject*)PyType_FromSpec(&geometry_stamp_spec);
    if (geometry_stamp_type == nullptr) return -1;
    Py_INCREF((PyObject*)geometry_stamp_type);
    if (PyModule_AddObject(module, "GeometryStamp", (PyObject*)geometry_stamp_type) < 0) {
        Py_DECREF((PyObject*)geometry_stamp_type);
        return -1;
    }
    computed_size_cell_type = (PyTypeObject*)PyType_FromSpec(&computed_size_cell_spec);
    if (computed_size_cell_type == nullptr) return -1;
    Py_INCREF((PyObject*)computed_size_cell_type);
    if (PyModule_AddObject(module, "ComputedSizeCell", (PyObject*)computed_size_cell_type) < 0) {
        Py_DECREF((PyObject*)computed_size_cell_type);
        return -1;
    }
    return 0;
}

FunctionCallback native_operation(PyObject* callback) { return lookup(callback, kOperations); }

FunctionCallback native_attribute_getter(PyObject* getter) { return lookup(getter, kGetters); }

bool native_attach_host_facade(Local<Object> holder, Local<Context> context)
{
    if (holder.IsEmpty() || context.IsEmpty()) return false;
    if (holder->InternalFieldCount() != OBJECT_INTERNAL_FIELDS) return false;
    Isolate* isolate = v8_compat::context_isolate(context);
    IsolateState* state = runtime_manager.find_isolate(isolate);
    if (state == nullptr) return false;
    if (holder->GetInternalField(PYTHON_MAGIC_FIELD) ==
        state->v8_string(V8StringId::PythonObjectMagic))
        return true;
    return attach_style_facade(holder, context) || attach_rect_facade(holder, context);
}

PyObject* native_clear_private(PyObject* /*self*/, PyObject* args)
{
    PyObject* object;
    const char* name;
    if (!PyArg_ParseTuple(args, "Os:clear_private", &object, &name)) return nullptr;
    Isolate* isolate = Isolate::GetCurrent();
    if (isolate == nullptr) Py_RETURN_NONE;
    HandleScope scope(isolate);
    IsolateState* state = runtime_manager.find_isolate(isolate);
    if (state == nullptr) Py_RETURN_NONE;
    Local<Context> current = isolate->GetCurrentContext();
    if (current.IsEmpty()) Py_RETURN_NONE;
    context_c* ctx = context_from_v8(current);
    if (ctx == nullptr) Py_RETURN_NONE;
    Local<Object> wrapper = state->cached_js_object(ctx, object);
    if (wrapper.IsEmpty()) Py_RETURN_NONE;
    Local<String> text;
    if (!String::NewFromUtf8(isolate, name, NewStringType::kInternalized).ToLocal(&text))
        Py_RETURN_NONE;
    Local<Private> key = Private::ForApi(isolate, text);
    if (!key.IsEmpty())
        (void)wrapper->DeletePrivate(current, key);
    Py_RETURN_NONE;
}
