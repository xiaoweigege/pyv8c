#pragma once
#include <cstdint>
#include <unordered_map>
#include "v8.h"

class WebSession;

// One owner and one Rust DOM per session. A live wrapper owns one Rust pin.
class ObjectRegistry final {
 public:
  enum class Kind : std::uint8_t { Node, Native };
  explicit ObjectRegistry(WebSession& session) : session_(session) {}
  ObjectRegistry(const ObjectRegistry&) = delete;
  ObjectRegistry& operator=(const ObjectRegistry&) = delete;

  v8::Local<v8::Object> Wrap(std::uint64_t id, Kind kind);
  std::uint64_t Unwrap(v8::Local<v8::Value> value, bool node_only) const;
  void Close();

 private:
  struct Wrapper {
    ObjectRegistry* registry;
    std::uint64_t id;
    Kind kind;
    v8::Global<v8::Object> object;
  };
  static void Collect(const v8::WeakCallbackInfo<Wrapper>&);
  void Release(std::uint64_t id);

  WebSession& session_;
  v8::Global<v8::Private> key_;
  // Rehash preserves entry addresses used by V8 weak callbacks.
  std::unordered_map<std::uint64_t, Wrapper> wrappers_;
  bool closed_ = false;
};
