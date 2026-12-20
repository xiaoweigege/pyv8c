#include "gil_scope.h"

#include <v8.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdlib>
#include <condition_variable>
#include <cstdint>
#include <limits>
#include <mutex>
#include <thread>
#include <vector>

// Keeping the GIL across a run of callbacks: the policy behind gil_scope.h.
//
// A callback that returns into script keeps the GIL when the script called back only
// a short while before (*gap*): it is in a loop of calls, and the next one will want
// the GIL again within microseconds.  Holding on is then cheaper than a handoff, and
// it is what CPython does for its own threads: one runs for a switch interval instead
// of trading the lock per bytecode.  The time a thread holds the GIL this way is
// bounded by *slice*:
//
//   * a callback returning after the slice is spent releases as it always did;
//   * a watcher thread asks V8 to interrupt a thread whose script has stopped calling
//     back, and the interrupt releases it at the next safepoint.  Script waiting in
//     ``Atomics.wait`` is woken for an interrupt too.
//
// The window keeps no Python state across the gap: it only skips the release.  Every
// path out of a window either releases or hands the GIL back to the Python code the
// window returns to, so nothing outside this file changes.

namespace gil_sticky {
namespace {

using Clock = std::chrono::steady_clock;

int64_t now_ns() noexcept
{
    return std::chrono::duration_cast<std::chrono::nanoseconds>(
        Clock::now().time_since_epoch()).count();
}

// 0 turns keeping off.  Set from Python with pyv8's ``gil_keeping``, or at load from
// ``PYV8_GIL_KEEPING=slice_us,gap_us`` (``PYV8_GIL_KEEPING=0`` turns it off).
//
// A 200us slice is short next to CPython's own 5ms switch interval, so a thread that
// waits for a keeper waits less than it would for a plain Python thread.  A 3us gap
// is a callback loop: with 20us, script between sparser callbacks ran under the GIL
// often enough to give back most of what the handoffs saved (measured on ten
// Turnstile pages: 1.26s of GIL per page at 20us against 1.10s at 3us).
std::atomic<int64_t> slice_ns{200'000};
std::atomic<int64_t> gap_ns{3'000};

const bool configured_from_environment = [] {
    const char* setting = std::getenv("PYV8_GIL_KEEPING");
    if (setting == nullptr || *setting == '\0') return false;
    char* end = nullptr;
    const double slice_us = std::strtod(setting, &end);
    if (end != setting && slice_us >= 0)
        slice_ns.store(static_cast<int64_t>(slice_us * 1000.0));
    if (end != nullptr && *end == ',') {
        const char* gap = end + 1;
        const double gap_us = std::strtod(gap, &end);
        if (end != gap && gap_us >= 0)
            gap_ns.store(static_cast<int64_t>(gap_us * 1000.0));
    }
    return true;
}();


struct Record {
    // Guards *isolate* against a watcher using it after its window closed.
    std::mutex mutex;
    // When this thread began holding the GIL for its callbacks; 0 when it is not.
    std::atomic<int64_t> since{0};
    std::atomic<bool> interrupting{false};
    v8::Isolate* isolate = nullptr;
    // Only this thread reads these.
    int64_t last_return = 0;
    int64_t gap = std::numeric_limits<int64_t>::max();
};

std::mutex registry_mutex;
std::condition_variable registry_wake;
std::vector<Record*>* registry = new std::vector<Record*>();  // never destroyed: threads outlive statics
std::atomic<int> holders{0};  // records with since != 0, give or take a race
bool watcher_started = false;

void release_in_interrupt(v8::Isolate*, void* data) noexcept;

void watch()
{
    std::unique_lock<std::mutex> lock(registry_mutex);
    for (;;) {
        const int64_t slice = slice_ns.load(std::memory_order_relaxed);
        if (slice == 0 || holders.load(std::memory_order_relaxed) <= 0) {
            registry_wake.wait_for(lock, std::chrono::milliseconds(50));
            continue;
        }
        const int64_t now = now_ns();
        for (Record* record : *registry) {
            const int64_t since = record->since.load(std::memory_order_acquire);
            if (since == 0 || now - since < slice ||
                record->interrupting.load(std::memory_order_relaxed))
                continue;
            std::lock_guard<std::mutex> guard(record->mutex);
            // Read again under the lock: a window that closed has cleared it, and its
            // isolate may be gone.
            if (record->since.load(std::memory_order_acquire) != since || record->isolate == nullptr)
                continue;
            record->interrupting.store(true, std::memory_order_relaxed);
            record->isolate->RequestInterrupt(release_in_interrupt, nullptr);
        }
        lock.unlock();
        std::this_thread::sleep_for(std::chrono::nanoseconds(std::max<int64_t>(slice / 2, 20'000)));
        lock.lock();
    }
}

struct Owner {
    Record* record = nullptr;
    ~Owner()
    {
        if (record == nullptr) return;
        std::lock_guard<std::mutex> lock(registry_mutex);
        auto& records = *registry;
        records.erase(std::remove(records.begin(), records.end(), record), records.end());
        if (record->since.load(std::memory_order_relaxed) != 0)
            holders.fetch_sub(1, std::memory_order_relaxed);
        delete record;
    }
};

thread_local Owner owner;

Record* record_of_thread()
{
    if (owner.record != nullptr) return owner.record;
    auto* record = new Record();
    std::lock_guard<std::mutex> lock(registry_mutex);
    registry->push_back(record);
    if (!watcher_started) {
        std::thread(watch).detach();
        watcher_started = true;
    }
    owner.record = record;
    return record;
}

// Ends this thread's slice.  Lock-free: the watcher re-reads *since* under the
// record's lock before it touches the isolate.
void end_slice(Record* record) noexcept
{
    if (record->since.exchange(0, std::memory_order_acq_rel) != 0)
        holders.fetch_sub(1, std::memory_order_relaxed);
    // An interrupt still queued for an isolate this thread left must not stop the
    // watcher from interrupting the next slice; a late one only releases early.
    record->interrupting.store(false, std::memory_order_relaxed);
}

// *data* is not used: an isolate that is not thread-bound may run its interrupt on
// another thread than the one that was holding, so it reads the running thread's own.
void release_in_interrupt(v8::Isolate*, void*) noexcept
{
    Record* record = owner.record;
    if (record == nullptr) return;
    record->interrupting.store(false, std::memory_order_relaxed);
    GILReleaseScope* window = bridge_gil_window;
    if (window == nullptr || !window->keeping_)
        return;  // it released on its own meanwhile
    window->keeping_ = false;
    end_slice(record);
    bridge_gil_saved_state = PyEval_SaveThread();
}

}  // namespace

void entered() noexcept
{
    Record* record = owner.record;
    if (record == nullptr) return;
    record->gap = record->last_return == 0 ? std::numeric_limits<int64_t>::max()
                                           : now_ns() - record->last_return;
}

bool keep() noexcept
{
    const int64_t slice = slice_ns.load(std::memory_order_relaxed);
    if (slice == 0) return false;
    Record* record;
    try { record = record_of_thread(); }
    catch (...) { return false; }
    const int64_t now = now_ns();
    record->last_return = now;
    if (record->gap > gap_ns.load(std::memory_order_relaxed))
        return false;  // script ran a while before this callback: no loop to keep for
    const int64_t since = record->since.load(std::memory_order_relaxed);
    if (since != 0)
        return now - since < slice;
    v8::Isolate* isolate = v8::Isolate::TryGetCurrent();
    if (isolate == nullptr) return false;
    {
        std::lock_guard<std::mutex> guard(record->mutex);
        record->isolate = isolate;
        record->since.store(now, std::memory_order_release);
    }
    if (holders.fetch_add(1, std::memory_order_relaxed) == 0)
        registry_wake.notify_one();
    return true;
}

bool begin_lazy() noexcept
{
    const int64_t slice = slice_ns.load(std::memory_order_relaxed);
    if (slice == 0) return false;
    Record* record;
    try { record = record_of_thread(); }
    catch (...) { return false; }
    const int64_t now = now_ns();
    const int64_t since = record->since.load(std::memory_order_relaxed);
    if (since != 0)
        return now - since < slice;
    v8::Isolate* isolate = v8::Isolate::TryGetCurrent();
    if (isolate == nullptr) return false;
    {
        std::lock_guard<std::mutex> guard(record->mutex);
        record->isolate = isolate;
        record->since.store(now, std::memory_order_release);
    }
    if (holders.fetch_add(1, std::memory_order_relaxed) == 0)
        registry_wake.notify_one();
    return true;
}

void released() noexcept
{
    Record* record = owner.record;
    if (record != nullptr && record->since.load(std::memory_order_relaxed) != 0)
        end_slice(record);
}

void window_closed() noexcept
{
    Record* record = owner.record;
    if (record == nullptr) return;
    // Taking the lock waits out a watcher that is interrupting this isolate right now.
    std::lock_guard<std::mutex> guard(record->mutex);
    end_slice(record);
    record->isolate = nullptr;
}

}  // namespace gil_sticky

// pyv8.gil_keeping(slice_us, gap_us) -> (previous slice_us, previous gap_us)
PyObject* gil_keeping(PyObject* self, PyObject* args)
{
    double slice_us = -1, gap_us = -1;
    if (!PyArg_ParseTuple(args, "|dd", &slice_us, &gap_us))
        return nullptr;
    const double previous_slice = gil_sticky::slice_ns.load() / 1000.0;
    const double previous_gap = gil_sticky::gap_ns.load() / 1000.0;
    if (slice_us >= 0)
        gil_sticky::slice_ns.store(static_cast<int64_t>(slice_us * 1000.0));
    if (gap_us >= 0)
        gil_sticky::gap_ns.store(static_cast<int64_t>(gap_us * 1000.0));
    return Py_BuildValue("(dd)", previous_slice, previous_gap);
}
