#pragma once
#include "resources/http_response.h"
#include <memory>
#include <functional>
#include <type_traits>
#include <unordered_map>

class V8Runtime;

// Owner-only. Rust dispatches only the Rust operation id.
class ResourceDispatcher final {
 public:
  using Handler = std::function<void(int, const HttpResponseView&)>;
  explicit ResourceDispatcher(V8Runtime& host) : host_(host) {}
  ResourceDispatcher(const ResourceDispatcher&) = delete;
  ResourceDispatcher& operator=(const ResourceDispatcher&) = delete;
  int Fetch(ObjectHandle, std::string_view url, std::string_view base,
            std::uint64_t deadline, std::uint64_t& key, Handler,
            PageResource kind = PageResource::Document);
  void Cancel(std::uint64_t key);
  void Deliver(std::uint64_t key);
  void Close();

 private:
  struct Request {
    explicit Request(Handler handler) : deliver(std::move(handler)) {}
    Handler deliver;
    Request(const Request&) = delete;
    Request& operator=(const Request&) = delete;
    ResourceLoadReply load{};
    ~Request() {
      pyv8c_port_destroy(load.dispatch.port);
      pyv8c_waiter_destroy(load.dispatch.waiter);
    }
  };
  static_assert(!std::is_copy_constructible_v<Request> && !std::is_copy_assignable_v<Request>);
  V8Runtime& host_;
  std::unordered_map<std::uint64_t, std::unique_ptr<Request>> active_;
};
