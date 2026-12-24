#pragma once
#include <cstddef>
#include <cstdint>
// Engine-private views. C++ forwards them without interpreting browser policy.
struct EngineBytes { const std::uint8_t* data; std::size_t len; };
struct EngineHeader { EngineBytes name, value; };
struct EngineBuffer {
  EngineBytes bytes;
  void* owner;
  void (*release)(void*);
};
struct EngineResourceCommand {
  std::uint64_t ticket;
  std::uint32_t kind, flags;
  EngineBytes url, method, origin, referrer, credentials, mode, redirect, source;
  const EngineHeader* headers;
  std::size_t headers_len;
  std::uint64_t timeout_ms, worker_id;
  EngineBytes body;
};
struct EngineResourceResponse {
  std::uint32_t kind, status, redirected, reserved;
  EngineBytes url, status_text, response_type;
  const EngineHeader* headers;
  std::size_t headers_len;
  EngineBuffer body;
};
static_assert(sizeof(EngineBytes)==16 && sizeof(EngineHeader)==32);
static_assert(sizeof(EngineResourceCommand)==192 && sizeof(EngineBuffer)==32);
static_assert(sizeof(EngineResourceResponse)==112);
static_assert(offsetof(EngineResourceCommand,body)==176 && offsetof(EngineResourceResponse,body)==80);
