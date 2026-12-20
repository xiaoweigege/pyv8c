#ifndef PYV8_GIL_SCOPE_H
#define PYV8_GIL_SCOPE_H

#include <Python.h>

// GIL bookkeeping.  The Limited API has no PyGILState_Check, so the bridge
// tracks it: an execution window saves the thread state, a callback boundary
// restores it.  A thread that has no Python thread state gets neither scope.

// Saved by the innermost open window; null while the GIL is held.
inline thread_local PyThreadState* bridge_gil_saved_state = nullptr;

class GILReleaseScope;
// The innermost window on this thread that released the GIL itself.
inline thread_local GILReleaseScope* bridge_gil_window = nullptr;

// Keeping the GIL across a run of callbacks.  See gil_sticky.cpp.
//
// Page script that calls into Python in a tight loop (``performance.now()`` in a
// proof-of-work, ``document.documentElement`` in a walk) gives the GIL up and takes it
// back once per call.  Alone that costs nothing; with ten page threads each of those
// takes becomes a handoff through the operating system, and ten pages ran a callback
// loop 3.4x slower in total than one page ran it ten times over.  So a window may keep
// the GIL when a callback returns into script that called back only moments ago, and
// the next callback finds it already held.  A keeper is bounded twice: it lets go as
// soon as a time slice is spent, and a watcher thread interrupts one whose script has
// stopped calling back.
namespace gil_sticky {
    // A callback is being entered; measures how long script ran since the last one.
    void entered() noexcept;
    // Whether the callback returning now should keep the GIL in its window.
    bool keep() noexcept;
    // The GIL is about to be released for real.
    void released() noexcept;
    // A window that runs script is opening: whether it may keep the GIL until the
    // script calls back, runs past the slice, or the window closes.
    bool begin_lazy() noexcept;
    // A window is closing: ends the slice, after any watcher interrupting this
    // isolate is done with it, since the isolate may be disposed once script returns.
    void window_closed() noexcept;
}

// Runs V8 without the GIL, so a thread waiting for the isolate stops holding it.
//
// A *lazy* window is one that only runs script: it may start out keeping the GIL, the
// way a callback keeps it (see gil_sticky), so a short call into V8 -- a property read,
// a listener that returns at once -- costs no handoff.  A window that can wait on
// another thread (a lock, a notification) must not be lazy: it would wait holding it.
class GILReleaseScope
{
public:
    explicit GILReleaseScope(bool lazy = false) noexcept
    {
        if (bridge_gil_saved_state != nullptr)  // an outer window already released it
            return;
        GILReleaseScope* outer = bridge_gil_window;
        // An outer window that is keeping the GIL had released it; it gets that state
        // back when this one closes, instead of the GIL this one found held.
        leave_released_ = outer != nullptr && outer->keeping_;
        if (leave_released_)
            outer->keeping_ = false;
        else if (lazy && gil_sticky::begin_lazy()) {
            saved_ = PyThreadState_Get();
            released_ = true;
            keeping_ = true;
            outer_ = outer;
            bridge_gil_window = this;
            return;
        }
        gil_sticky::released();
        saved_ = PyEval_SaveThread();
        bridge_gil_saved_state = saved_;
        released_ = true;
        outer_ = outer;
        bridge_gil_window = this;
    }

    ~GILReleaseScope()
    {
        if (!released_)
            return;
        bridge_gil_window = outer_;
        gil_sticky::window_closed();
        if (keeping_) {  // a callback kept the GIL: this thread already holds it
            keeping_ = false;
            if (leave_released_) {
                gil_sticky::released();
                bridge_gil_saved_state = PyEval_SaveThread();
            }
            return;
        }
        if (leave_released_)  // still released, as the outer window expects
            return;
        bridge_gil_saved_state = nullptr;
        PyEval_RestoreThread(saved_);
    }

    GILReleaseScope(const GILReleaseScope&) = delete;
    GILReleaseScope& operator=(const GILReleaseScope&) = delete;

    bool released() const noexcept { return released_; }

    // The GIL is held although this window released it: script is running between
    // callbacks that are close together.  Only this thread reads or writes it.
    bool keeping_ = false;

private:
    PyThreadState* saved_ = nullptr;
    GILReleaseScope* outer_ = nullptr;
    bool released_ = false;
    bool leave_released_ = false;
};

// V8 -> Python: take the GIL back.  No-op when this thread already holds it.
class GILAcquireScope
{
public:
    GILAcquireScope() noexcept
    {
        PyThreadState* saved = bridge_gil_saved_state;
        if (saved == nullptr) {
            GILReleaseScope* window = bridge_gil_window;
            if (window != nullptr && window->keeping_) {  // kept since the last callback
                window->keeping_ = false;
                resumed_ = true;
                gil_sticky::entered();
            }
            return;
        }
        gil_sticky::entered();
        bridge_gil_saved_state = nullptr;
        PyEval_RestoreThread(saved);
        restored_ = true;
    }

    ~GILAcquireScope()
    {
        if (!restored_ && !resumed_)
            return;
        GILReleaseScope* window = bridge_gil_window;
        if (window != nullptr && gil_sticky::keep()) {
            window->keeping_ = true;
            return;
        }
        gil_sticky::released();
        bridge_gil_saved_state = PyEval_SaveThread();
    }

    GILAcquireScope(const GILAcquireScope&) = delete;
    GILAcquireScope& operator=(const GILAcquireScope&) = delete;

private:
    bool restored_ = false;
    bool resumed_ = false;
};

// One V8 call with the GIL released.  The operation must touch V8 only, and must not
// wait on another thread outside V8: script, compiling, property access.
template <class Operation>
auto without_gil(Operation&& operation) -> decltype(operation())
{
    GILReleaseScope window(true);
    return operation();
}

// The same, for an operation that can block on another thread: it never keeps the GIL.
template <class Operation>
auto without_gil_blocking(Operation&& operation) -> decltype(operation())
{
    GILReleaseScope window;
    return operation();
}

#endif
