#pragma once
#include <cstddef>
#include <cstdint>
struct ResourceBytes { const std::uint8_t* data; std::size_t len; };
struct ResourceHeader { ResourceBytes name, value; };
enum class RedirectMode : std::uint32_t { Manual, Follow, Error };
enum class PageResource : std::uint32_t { Document, Fetch, FetchInclude, FetchOmit };
enum class CredentialsMode : std::uint32_t { Explicit, Include, SameOrigin, Omit };
enum class ResponseMode : std::uint32_t { Transport, SameOrigin, Cors };
// A zero enqueue status transfers one reply obligation. Input views expire at return.
// finish consumes the opaque ticket even after cancellation. 0 = pass, -1 = failure.
using HookFinish = void (*)(void*, std::int32_t, const ResourceHeader*, std::size_t, ResourceBytes);
using HookActive = bool (*)(const void*);
using HookSubmit = std::int32_t (*)(std::uint64_t, ResourceBytes, ResourceBytes, const ResourceHeader*,
                                    std::size_t, ResourceBytes, void*, HookFinish, HookActive);
struct ResourceRequestView {
  ResourceBytes url, method;
  const ResourceHeader* headers;
  std::size_t headers_len;
  ResourceBytes body;
  ResourceBytes initiator{};
  RedirectMode redirect{};
  CredentialsMode credentials{};
  ResponseMode mode{};
  std::uint64_t hook_id{};
  HookSubmit hook{};
};
static_assert(sizeof(ResourceBytes) == 16 && sizeof(ResourceHeader) == 32);
static_assert(sizeof(ResourceRequestView) == 112 && alignof(ResourceRequestView) == 8);
static_assert(offsetof(ResourceRequestView, url) == 0 && offsetof(ResourceRequestView, method) == 16 &&
              offsetof(ResourceRequestView, headers) == 32 && offsetof(ResourceRequestView, headers_len) == 40 &&
              offsetof(ResourceRequestView, body) == 48 && offsetof(ResourceRequestView, initiator) == 64 &&
              offsetof(ResourceRequestView, redirect) == 80 && offsetof(ResourceRequestView, credentials) == 84 &&
              offsetof(ResourceRequestView, mode) == 88 &&
              offsetof(ResourceRequestView, hook_id) == 96 && offsetof(ResourceRequestView, hook) == 104);
