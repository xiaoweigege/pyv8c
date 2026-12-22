#pragma once
#include "runtime/realm.h"
#include <span>

namespace pyv8c::bridge {
using ByteSink = void(*)(void*,const std::uint8_t*,std::size_t);
}
extern "C" int bindings_version(const std::uint8_t*,std::size_t,pyv8c::bridge::ByteSink,void*) noexcept;
extern "C" int bindings_catalog(const std::uint8_t*,std::size_t,pyv8c::bridge::ByteSink,void*) noexcept;

namespace pyv8c {
namespace bridge {
struct State;
struct Session;
}
class Bindings final {
 public:
  using Wake = void (*)(void*);
  Bindings(Engine&, std::span<const std::uint8_t> idl, std::uint64_t worker_id = 0,
           const char* worker_url = nullptr, Wake wake = nullptr, void* wake_data = nullptr);
  std::string_view Diagnostics(bool reset);
  using TraceSink = void (*)(void*, const char*, std::size_t);
  bool Trace(std::string_view command, TraceSink, void*) noexcept;
  ~Bindings();
  Bindings(const Bindings&) = delete;
  Bindings& operator=(const Bindings&) = delete;
  Realm::Installer installer(std::uint64_t elapsed_ns = 0);
  std::uint64_t TaskWait(const Realm&) const noexcept;
  Result RunTask(Realm&);
  bridge::Session* session() const noexcept;
  using Fn = int (*)(void*, const char*, std::size_t, void (*)(void*, const char*, std::size_t), void*);
  void Override(const char* interface_name, const char* key, const char* kind, const char* fixed_json,
                Fn callback, void* data);
  void Environment(std::string_view json, const void* profile = nullptr);
  void Mount(v8::Local<v8::Context> context, std::string_view snapshot);

 private:
  std::unique_ptr<bridge::State> state_;
};
}  // namespace pyv8c
