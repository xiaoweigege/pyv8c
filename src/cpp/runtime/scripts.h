#pragma once

#include <v8.h>
#include <list>
#include <string>
#include <string_view>

namespace pyv8c {
// Compiled scripts belong to exactly one Realm and its owner. Limits bound retained
// source, not the engine's JIT heap. Results and runtime exceptions are not cached.
class ScriptCache final {
 public:
  v8::MaybeLocal<v8::Script> Compile(v8::Local<v8::Context>, std::string_view source,
                                     std::string_view filename);

 private:
  struct Entry {
    std::string source, filename;
    v8::Global<v8::UnboundScript> script;
    std::size_t bytes() const { return source.size() + filename.size(); }
  };
  static constexpr std::size_t kEntries = 64, kBytes = 256 * 1024, kSourceBytes = 64 * 1024;
  std::list<Entry> entries_;
  std::size_t bytes_ = 0;
};
}  // namespace pyv8c
