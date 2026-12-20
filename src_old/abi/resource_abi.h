#pragma once
#include "scheduler_abi.h"

inline constexpr std::uint32_t kResourceAbiVersion = 11;
static_assert(kResourceAbiVersion == 11);
struct ResourceBytes { const std::uint8_t* data; std::size_t len; };
struct HttpOptions {
  ResourceBytes proxy, ca_pem;
  std::size_t max_body;  // Decoded bytes, zero = 64 MiB.
  std::uint32_t chrome_major, reserved;  // Zero = default transport, no preset.
};
static_assert(sizeof(HttpOptions) == 48 && offsetof(HttpOptions, proxy) == 0 &&
              offsetof(HttpOptions, ca_pem) == 16 && offsetof(HttpOptions, max_body) == 32 &&
              offsetof(HttpOptions, chrome_major) == 40 && offsetof(HttpOptions, reserved) == 44);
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
using ResourceStartCallback = std::int32_t (*)(void*, const ResourceRequestView*, const OperationPort*, void**);
using ResourceJobCallback = std::int32_t (*)(void*, void*);
using ResourceCloseCallback = std::int32_t (*)(void*);
struct ResourceProviderCallbacks {
  void* context;
  ResourceStartCallback start;
  ResourceJobCallback cancel, release;
  ResourceCloseCallback close;
};
struct ResourceLoadReply { OperationHandle operation; DispatchHandles dispatch; };
struct RustHttpResponseView { std::uint32_t status, reserved; ResourceBytes url, body; std::uint64_t header_count; };
struct RustHttpResponseHeaderView { ResourceBytes name, value; };
struct ResourceStats {
  std::uint64_t started, active, completed, cancelled, start_failures, cleanup_failures;
  std::int32_t last_error;
  std::uint32_t reserved;
};
static_assert(sizeof(ResourceBytes) == 16 && sizeof(ResourceHeader) == 32);
static_assert(sizeof(ResourceRequestView) == 112 && alignof(ResourceRequestView) == 8);
static_assert(offsetof(ResourceRequestView, url) == 0 && offsetof(ResourceRequestView, method) == 16 &&
              offsetof(ResourceRequestView, headers) == 32 && offsetof(ResourceRequestView, headers_len) == 40 &&
              offsetof(ResourceRequestView, body) == 48 && offsetof(ResourceRequestView, initiator) == 64 &&
              offsetof(ResourceRequestView, redirect) == 80 && offsetof(ResourceRequestView, credentials) == 84 &&
              offsetof(ResourceRequestView, mode) == 88 &&
              offsetof(ResourceRequestView, hook_id) == 96 && offsetof(ResourceRequestView, hook) == 104);
static_assert(sizeof(ResourceProviderCallbacks) == 40 && alignof(ResourceProviderCallbacks) == 8);
static_assert(offsetof(ResourceProviderCallbacks, context) == 0 && offsetof(ResourceProviderCallbacks, start) == 8 &&
              offsetof(ResourceProviderCallbacks, cancel) == 16 && offsetof(ResourceProviderCallbacks, release) == 24 &&
              offsetof(ResourceProviderCallbacks, close) == 32);
static_assert(sizeof(ResourceLoadReply) == 32 && offsetof(ResourceLoadReply, dispatch) == 16);
static_assert(sizeof(RustHttpResponseView) == 48 && alignof(RustHttpResponseView) == 8 &&
              offsetof(RustHttpResponseView, status) == 0 && offsetof(RustHttpResponseView, url) == 8 &&
              offsetof(RustHttpResponseView, body) == 24 && offsetof(RustHttpResponseView, header_count) == 40);
static_assert(sizeof(RustHttpResponseHeaderView) == 32 && alignof(RustHttpResponseHeaderView) == 8);
static_assert(sizeof(ResourceStats) == 56 && alignof(ResourceStats) == 8);
static_assert(offsetof(ResourceStats, started) == 0 && offsetof(ResourceStats, active) == 8 &&
              offsetof(ResourceStats, completed) == 16 && offsetof(ResourceStats, cancelled) == 24 &&
              offsetof(ResourceStats, start_failures) == 32 && offsetof(ResourceStats, cleanup_failures) == 40 &&
              offsetof(ResourceStats, last_error) == 48 && offsetof(ResourceStats, reserved) == 52);

// Owner calls only. Install once; successful install transfers context lifetime
// to close(). All four callbacks are mandatory, owner-only and outside locks.
// They must not block, unwind or reenter Runtime APIs. Completion port calls are
// allowed. Views/port passed to start are borrowed for that call; background work
// must copy data and clone its port. A partial job on startup error is cleaned up.
// cancel requests stop; release always follows, even if cancel fails. close runs
// after all jobs release. Each callback reports cleanup errors by return status.
// Callback providers return their own bytes. Built-in HTTP replies use HPR1:
// magic, u16 status, length-prefixed URI, u32 count, count pairs of length-prefixed
// name/value, remaining bytes = decoded body. Integers and u32 lengths are LE.
enum class SocketEvent : std::uint32_t { Open = 1, Text = 2, Binary = 3, Close = 4, Error = 5 };
// Owner-only, nonblocking, no reentry. Context lives through terminal notification.
// Bytes borrowed during callback: protocol, text/binary, LE u16 + reason, or LE i32 error.
using SocketCallback = void (*)(void*, OperationHandle, SocketEvent, ResourceBytes);
extern "C" {
std::int32_t pyv8c_websocket_start(Runtime*, const OperationOptions*, const ResourceRequestView*,
                                    SocketCallback, void*, ResourceLoadReply*);
std::int32_t pyv8c_websocket_send(Runtime*, OperationHandle, SocketEvent, ResourceBytes);
std::int32_t pyv8c_websocket_close(Runtime*, OperationHandle, std::uint16_t, ResourceBytes, std::uint64_t);
std::uint32_t pyv8c_resource_abi_version();
std::int32_t pyv8c_http_response_view(const OperationReply*, RustHttpResponseView*);
std::int32_t pyv8c_http_response_headers(const OperationReply*, RustHttpResponseHeaderView*, std::size_t);
std::int32_t pyv8c_resource_ready_take(Runtime*, OperationHandle, OperationReply*);
std::int32_t pyv8c_page_resource_start(Runtime*, ObjectHandle, std::uint64_t, ResourceBytes, ResourceBytes, PageResource, ResourceLoadReply*);
std::int32_t pyv8c_http_configure(Runtime*, ObjectHandle profile, const HttpOptions*);
std::int32_t pyv8c_resource_provider_install(Runtime*, const ResourceProviderCallbacks*);
std::int32_t pyv8c_resource_start(Runtime*, const OperationOptions*, const ResourceRequestView*, ResourceLoadReply*);
std::int32_t pyv8c_resource_stats(Runtime*, ResourceStats*);
}
