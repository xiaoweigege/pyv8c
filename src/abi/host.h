#pragma once
#include <cstddef>
#include <cstdint>

// Engine primitives shared by all owner threads. Calls never transfer allocator
// ownership; the sink copies the borrowed bytes before the call returns.
struct EngineSession;
using ResourceSink = void (*)(void*, std::uint64_t, const std::uint8_t*, std::size_t,
                              const std::uint8_t*, std::size_t);
using Sink = void (*)(void*, const char*, std::size_t);
// Sync, host-owned Jar; neither read nor sink may call JS or run a loader.
using ReadCookies = bool (*)(const void*, const char*, std::size_t, Sink, void*);
// Borrowed until nr_engine_destroy returns. May run on other threads; the
// callback only wakes the owner and never calls back into the engine.
using OwnerWake = void (*)(void*);
using LogSink = bool (*)(void*, std::uint8_t, const char*, std::size_t);
using Extension = int (*)(void*, const char*, std::size_t, Sink, void*);
struct OverrideEntry {
  // Null fixed and callback denote environment provenance only (trace).
  const char *interface_name, *member, *kind, *fixed;
  Extension callback;
  void* data;
};
static_assert(sizeof(OverrideEntry) == 48 && offsetof(OverrideEntry, data) == 40);
extern "C" {
// Engine ABI has its own namespace and version, independent of the legacy Host SDK.
// Allocated and released by Rust inside the engine DLL. The caller owns
// one reference. Session creation only borrows it for the duration of the call.
struct EngineProfile;
// Keep the jar alive through destruction of the profile and all sessions.
EngineProfile* nr_engine_profile_create(ReadCookies, const void* jar) noexcept;
void nr_engine_profile_destroy(EngineProfile*) noexcept;
__declspec(dllexport) std::uint32_t nr_engine_abi() noexcept;
__declspec(dllexport) std::int32_t nr_engine_initialize(const char* directory) noexcept;
__declspec(dllexport) std::int32_t nr_engine_shutdown() noexcept;
__declspec(dllexport) std::int32_t nr_engine_create(const std::uint8_t* idl, std::size_t idl_len,
                                                    const char* environment, const OverrideEntry*,
                                                    std::size_t count, EngineSession** out, Sink sink,
                                                    void* data, std::uint64_t worker_id,
                                                    const char* worker_url, OwnerWake wake,
                                                    void* wake_data, LogSink log, void* log_data,
                                                    const EngineProfile* profile) noexcept;
std::int32_t nr_engine_catalog_idl(const std::uint8_t*,std::size_t,Sink,void*) noexcept;
// Source and filename are borrowed UTF-8 spans. Empty filenames denote anonymous scripts.
__declspec(dllexport) std::int32_t nr_engine_eval(EngineSession*, const char* source, std::size_t size,
                                                  const char* filename, std::size_t filename_len,
                                                  bool stringify, Sink sink, void* data) noexcept;
// Owner only. UINT64_MAX means no deadline; UINT64_MAX-1 requests a drain;
// UINT64_MAX-2 acknowledges a completed top-level load once; UINT64_MAX-3
// requests an orderly exit from this owner's task loop.
// Synchronous spans; empty metadata cancels a ticket. No V8 entry during drain/completion.
__declspec(dllexport) bool nr_engine_resources(EngineSession*, ResourceSink, void*) noexcept;
__declspec(dllexport) bool nr_engine_resource_complete(EngineSession*, std::uint64_t, const std::uint8_t*,
    std::size_t, const std::uint8_t*, std::size_t) noexcept;
__declspec(dllexport) std::uint64_t nr_engine_task_wait(EngineSession*) noexcept;
__declspec(dllexport) std::int32_t nr_engine_task_run(EngineSession*, Sink, void*) noexcept;
__declspec(dllexport) void nr_engine_interrupt(EngineSession*) noexcept;
__declspec(dllexport) void nr_engine_reset(EngineSession*) noexcept;
__declspec(dllexport) void nr_engine_destroy(EngineSession*) noexcept;
__declspec(dllexport) std::int32_t nr_engine_diagnostics(EngineSession*, bool, Sink, void*) noexcept;
__declspec(dllexport) std::int32_t nr_engine_trace(EngineSession*, const char* command, std::size_t size,
                                                   Sink, void*) noexcept;
#ifdef PYV8C_NAVIGATION
__declspec(dllexport) std::int32_t nr_engine_commit(EngineSession*, const char*, std::size_t,
                                                    std::uint64_t elapsed_ns, Sink sink,
                                                    void* data) noexcept;
__declspec(dllexport) void nr_engine_cancel_load(EngineSession*) noexcept;
#endif
}
