#pragma once
#include "bridge.h"

namespace pyv8c::bridge {
// Slot.first selects a Web IDL conversion. The engine never dispatches by name.
enum class DataShape : Id {
  Empty, Text, TwoTexts, OptionalSecond, Params, ForEach, OptionalText, Blob,
  File, Slice, Decoder, Decode, EncodeInto, Clone, Wrapped
};
struct DataArg {
  enum Tag : Id { Missing, Text, Bytes, Handle, Number, Boolean, Pairs } tag;
  Id size;
  std::uint64_t payload;
  const void* data;
};
struct DataObject {
  std::uint64_t handle;
  Id brand;
};
struct Slice {
  const char* data;
  std::size_t size;
};
struct Iteration {
  Slice items[2];
  Id count;
};
struct DataReply {
  enum Kind : Id {
    Undefined, Null, Boolean, Number, Text, Strings, Bind, Object, SameObject,
    TypeError, RangeError, Throw, Iterator, ForEach, Bytes, Encoded, Date, Deferred, Buffer
  } kind;
  Id brand;
  std::uint64_t handle;
  double number;
  const void* data;
  std::size_t size;
  void* storage;
};
static_assert(sizeof(DataArg) == 24 && sizeof(DataObject) == 16 && sizeof(DataReply) == 48);
static_assert(sizeof(Slice) == 16 && sizeof(Iteration) == 40);
extern "C" {
bool bindings_data(Session*, Id slot, Id realm, std::uint64_t receiver, const DataArg*, std::size_t, DataReply*) noexcept;
void bindings_cancel_reads(Session*, Id realm) noexcept;
void bindings_data_drop(void*) noexcept;
bool bindings_is_blob(const Session*, std::uint64_t) noexcept;
bool bindings_clone_object(Session*, std::uint64_t, DataObject*) noexcept;
DataObject bindings_data_exception(Session*, const char*, const char*) noexcept;
bool bindings_next(Session*, std::uint64_t source, std::uint64_t cursor, Iteration*) noexcept;
bool bindings_complete(Session*, std::uint64_t ticket, DataReply*) noexcept;
}
}  // namespace pyv8c::bridge
