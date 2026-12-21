#include "host.h"
#include "bridge/bindings.h"
#include "bridge/effects.h"
#include "runtime/realm.h"
#include <filesystem>
#include <mutex>

namespace {
std::mutex service_mutex;
std::unique_ptr<pyv8c::Platform> platform;
std::shared_ptr<v8::Platform> Acquire() {
  std::lock_guard guard(service_mutex);
  if (!platform)
    throw std::logic_error("Runtime is not initialized");
  return platform->Acquire();
}

template <class Function>
int Invoke(Sink sink, void *data, Function run) noexcept {
  try {
    return run();
  } catch (const std::exception &error) {
    const std::string_view message(error.what());
    sink(data, message.data(), message.size());
  } catch (...) {
    return 255;
  }
  return 1;
}
} // namespace

struct EngineSession {
  pyv8c::Engine engine{Acquire()};
  v8::Isolate *const vm{engine.isolate()};
  pyv8c::Agent agent{engine};
  pyv8c::Bindings bindings;
  std::unique_ptr<pyv8c::Realm> realm;

  // Record what actually unwound on the owner. A late interrupt can arrive
  // after a successful return and must not cancel an unrelated delivery.
  bool terminated = false;
  int Status(pyv8c::Result::Status status) noexcept {
    terminated = status == pyv8c::Result::Terminated;
    return static_cast<int>(status);
  }

  EngineSession(std::span<const uint8_t> idl, const char *environment,
                const OverrideEntry *entries, std::size_t count)
      : bindings(engine, idl) {
    if (environment)
      bindings.Environment(environment);
    for (std::size_t i = 0; i < count; ++i) {
      const auto &e = entries[i];
      bindings.Override(e.interface_name, e.member, e.kind, e.fixed, e.callback,
                        e.data);
    }
  }
  pyv8c::Realm &Current() {
    // The navigation owner commits about:blank immediately after creation.
    // The standalone target instead installs a Realm on its first evaluation.
    if (!realm)
      realm = std::make_unique<pyv8c::Realm>(agent, bindings.installer());
    return *realm;
  }
};

namespace {
std::int32_t ReadIdl(std::int32_t (*read)(const std::uint8_t *, std::size_t,
                                          pyv8c::bridge::ByteSink, void *),
                     const std::uint8_t *idl, std::size_t size, Sink sink,
                     void *data) noexcept {
  if (!idl || !size || !sink)
    return 1;
  try {
    std::pair<Sink, void *> relay{sink, data};
    return read(
        idl, size,
        [](void *out, const std::uint8_t *bytes, std::size_t len) {
          auto *p = static_cast<std::pair<Sink, void *> *>(out);
          p->first(p->second, reinterpret_cast<const char *>(bytes), len);
        },
        &relay);
  } catch (...) {
    return 255;
  }
}
} // namespace
std::int32_t nr_engine_validate_idl(const std::uint8_t *idl, std::size_t size,
                                    Sink sink, void *data) noexcept {
  return ReadIdl(bindings_version, idl, size, sink, data);
}
std::int32_t nr_engine_catalog_idl(const std::uint8_t *idl, std::size_t size,
                                   Sink sink, void *data) noexcept {
  return ReadIdl(bindings_catalog, idl, size, sink, data);
}

std::uint32_t nr_engine_abi() noexcept { return 0x4e520008U; }

std::int32_t nr_engine_initialize(const char *directory) noexcept {
  if (!directory)
    return 1;
  try {
    std::lock_guard guard(service_mutex);
    if (!platform) {
      auto path = std::filesystem::u8path(directory) / "icudtl.dat";
      if (!std::filesystem::is_regular_file(path))
        return 7;
      platform = std::make_unique<pyv8c::Platform>(path.string().c_str());
    }
    return 0;
  } catch (...) {
    return 255;
  }
}

std::int32_t nr_engine_shutdown() noexcept {
  std::lock_guard guard(service_mutex);
  if (platform && platform->InUse())
    return 1;
  platform.reset();
  return 0;
}

std::int32_t nr_engine_create(const uint8_t *idl, std::size_t len,
                              const char *environment,
                              const OverrideEntry *entries, std::size_t count,
                              EngineSession **out, Sink sink,
                              void *data) noexcept {
  if (!idl || !len || !out || !sink || (count && !entries))
    return 1;
  *out = nullptr;
  return Invoke(sink, data, [&] {
    *out = new EngineSession({idl, len}, environment, entries, count);
    return 0;
  });
}
std::int32_t nr_engine_eval(EngineSession *session, const char *source,
                            std::size_t size, const char *filename,
                            std::size_t filename_len, Sink sink, void *data) noexcept {
  if (!session || !source || !filename || !sink)
    return 1;
  return Invoke(sink, data, [&] {
    const auto result = session->Current().Evaluate({source, size}, {filename, filename_len});
    sink(data, result.text.data(), result.text.size());
    return session->Status(result.status);
  });
}
// Only this operation is allowed off-owner, protected by the current JS ticket.
void nr_engine_interrupt(EngineSession *session) noexcept {
  session->vm->TerminateExecution();
}
void nr_engine_reset(EngineSession *session) noexcept {
  session->vm->CancelTerminateExecution();
  if (session->terminated && session->realm) {
    session->terminated = false;
    v8::Isolate::Scope entered(session->vm);
    v8::HandleScope handles(session->vm);
    pyv8c::bridge::ResetDelivery(session->realm->context());
  }
}
void nr_engine_destroy(EngineSession *session) noexcept { delete session; }
std::int32_t nr_engine_diagnostics(EngineSession *session, bool reset,
                                   Sink sink, void *data) noexcept {
  if (!session || !sink)
    return 1;
  return Invoke(sink, data, [&] {
    auto report = session->bindings.Diagnostics(reset);
    sink(data, report.data(), report.size());
    return 0;
  });
}

std::int32_t nr_engine_trace(EngineSession *session, const char *command,
                             std::size_t size, Sink sink, void *data) noexcept {
  if (!session || !command || !sink)
    return 1;
  return session->bindings.Trace({command, size}, sink, data) ? 0 : 1;
}

extern "C" bool bindings_resources(pyv8c::bridge::Session*, std::uint32_t, ResourceSink, void*) noexcept;
extern "C" bool bindings_resource_complete(pyv8c::bridge::Session*, std::uint32_t, std::uint64_t,
    const std::uint8_t*, std::size_t, const std::uint8_t*, std::size_t) noexcept;

bool nr_engine_resources(EngineSession* s, ResourceSink emit, void* data) noexcept {
  return s && s->realm && emit && bindings_resources(s->bindings.session(), s->realm->id(), emit, data);
}
bool nr_engine_resource_complete(EngineSession* s, std::uint64_t id, const std::uint8_t* meta,
    std::size_t len, const std::uint8_t* body, std::size_t size) noexcept {
  return s && s->realm && bindings_resource_complete(s->bindings.session(), s->realm->id(), id,
                                                      meta, len, body, size);
}

std::uint64_t nr_engine_task_wait(EngineSession *session) noexcept {
  return session && session->realm ? session->bindings.TaskWait(*session->realm) : UINT64_MAX;
}
std::int32_t nr_engine_task_run(EngineSession *session, Sink sink, void *data) noexcept {
  if (!session || !session->realm || !sink)
    return 1;
  return Invoke(sink, data, [&] {
    const auto result = session->bindings.RunTask(*session->realm);
    if (result.status == pyv8c::Result::Exception)
      sink(data, result.text.data(), result.text.size());
    return session->Status(result.status);
  });
}
#ifdef PYV8C_NAVIGATION
std::int32_t nr_engine_script(EngineSession *session, const char *source,
                              std::size_t size, const char *filename,
                              std::size_t filename_len, Sink sink,
                              void *data) noexcept {
  if (!session || !source || !filename || !sink)
    return 1;
  return Invoke(sink, data, [&] {
    const auto result = session->Current().Execute({source, size}, {filename, filename_len});
    if (result.status == pyv8c::Result::Exception) {
      sink(data, result.text.data(), result.text.size());
      return 3; // Script exception, distinct from engine failure or
                // termination.
    }
    return session->Status(result.status);
  });
}
std::int32_t nr_engine_commit(EngineSession *session, const char *snapshot,
                              std::size_t size, std::uint64_t elapsed_ns, Sink sink,
                              void *data) noexcept {
  if (!session || !snapshot || !sink)
    return 1;
  return Invoke(sink, data, [&] {
    auto replacement = std::make_unique<pyv8c::Realm>(
        session->agent, session->bindings.installer(elapsed_ns));
    {
      v8::Isolate::Scope entered(session->vm);
      v8::HandleScope handles(session->vm);
      const auto context = replacement->context();
      v8::Context::Scope scope(context);
      session->bindings.Mount(context, {snapshot, size});
    }
    session->realm.swap(replacement);
    return 0;
  });
}
std::int32_t nr_engine_ready(EngineSession *session, std::int32_t state,
                             Sink sink, void *data) noexcept {
  if (!session || !sink)
    return 1;
  return Invoke(sink, data, [&] {
    v8::Isolate::Scope entered(session->vm);
    v8::HandleScope handles(session->vm);
    const auto context = session->Current().context();
    v8::Context::Scope scope(context);
    session->bindings.Ready(context, state);
    return 0;
  });
}
std::int32_t nr_engine_event(EngineSession *session, bool window,
                             const char *name, bool bubbles, Sink sink,
                             void *data) noexcept {
  if (!session || !sink || !name)
    return 1;
  return Invoke(sink, data, [&] {
    v8::Isolate::Scope entered(session->vm);
    v8::HandleScope handles(session->vm);
    const auto context = session->Current().context();
    const bool top_level = !session->vm->InContext();
    v8::Context::Scope scope(context);
    v8::TryCatch caught(session->vm);
    const bool ok =
        pyv8c::bridge::DispatchLifecycle(context, window, name, bubbles, top_level);
    if (caught.HasTerminated() || session->vm->IsExecutionTerminating())
      return session->Status(pyv8c::Result::Terminated);
    if (top_level)
      context->GetMicrotaskQueue()->PerformCheckpoint(session->vm);
    if (caught.HasTerminated() || session->vm->IsExecutionTerminating())
      return session->Status(pyv8c::Result::Terminated);
    return ok && !caught.HasCaught() ? 0 : 1;
  });
}
#endif
