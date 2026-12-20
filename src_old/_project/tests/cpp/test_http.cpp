#include "support/web_session.h"
#include "test_support.h"
#include "probe_abi.h"
#include "resources/http_response.h"
#include <chrono>
#include <fstream>
#include <stdexcept>
#include <string>

namespace pyv8c::tests {
namespace {
using namespace std::literals;
void Require(bool ok, const char* message) {
  if (!ok) throw std::runtime_error(message);
}
ResourceBytes Bytes(std::string_view s) {
  return {reinterpret_cast<const std::uint8_t*>(s.data()), s.size()};
}
struct Request {
  ResourceLoadReply load{};
  OperationReply result{};
  Request(V8Runtime& host, TestPage page, std::string_view url, std::string_view body = {},
          std::uint64_t budget = 5000000000ULL, RedirectMode redirect = RedirectMode::Manual,
          CredentialsMode credentials = CredentialsMode::Explicit, ResponseMode mode = ResponseMode::Transport) {
    Require(host.Run([&](auto& owner) {
      std::uint64_t now;
      if (owner.OperationTime(&now)) return false;
      const OperationOptions options{page.page, page.document, now + budget, nullptr, 0,
          static_cast<std::uint32_t>(OperationKind::Resource), kOperationDocumentBound};
      const ResourceHeader header{Bytes("X-Test"), Bytes("snapshot")};
      const bool scoped = mode != ResponseMode::Transport;
      const ResourceRequestView request{Bytes(url), Bytes(body.empty() ? "get" : "post"), &header, scoped ? 0u : 1u,
          Bytes(body), scoped ? Bytes("https://fixture.invalid") : ResourceBytes{}, redirect, credentials, mode};
      return pyv8c_resource_start(owner.runtime(), &options, &request, &load) == 0;
    }), "HTTP submission");
    Require(pyv8c_waiter_take(load.dispatch.waiter, 0, &result) == 12, "inline HTTP completion");
  }
  Request(const Request&) = delete;
  ~Request() {
    pyv8c_port_destroy(load.dispatch.port);
    pyv8c_waiter_destroy(load.dispatch.waiter);
    pyv8c_operation_reply_free(&result);
  }
  void Wait(V8Runtime& host) {
    for (;;) {
      const auto status = pyv8c_waiter_take(load.dispatch.waiter, 0, &result);
      if (!status) return;
      TaskRun task{};
      Require(status == 12 && !host.RunOneTask(6000000000ULL, &task) && task != TaskRun::Idle, "HTTP wait");
    }
  }
};
std::string Fetch(V8Runtime& host, TestPage page, const std::string& url, int status = 200,
                  std::string_view body = {}) {
  Request request(host, page, url, body);
  request.Wait(host);
  auto view = HttpResponseView::Decode(request.result);
  if (!view || view->status != status || view->url != url)
    throw std::runtime_error(url + " unexpected response, error=" + std::to_string(request.result.info.error) +
                             " status=" + std::to_string(view ? view->status : 0));
  if (status == 404) {
    std::string cookies;
    for (auto [key, value] : view->headers) if (key == "set-cookie") cookies += value;
    Require(cookies == "a=1b=2", "duplicate response headers");
  }
  return std::string(view->body);
}
}

void CheckCookieResponse(V8Runtime& host, TestPage page, std::string_view url, std::string_view expected) {
  Request req(host, page, url, {}, 5000000000ULL, RedirectMode::Follow, CredentialsMode::Include);
  req.Wait(host);
  auto response = HttpResponseView::Decode(req.result);
  Require(response && response->status == 200 && response->body == expected, "profile cookie exchange");
}

bool ExerciseHttp(V8Platform& environment, char** args) {
  const auto http = "http://127.0.0.1:"s + args[0];
  const auto https = "https://127.0.0.1:"s + args[1];
  const auto proxy = "http://probe:secret@127.0.0.1:"s + args[2];
  std::ifstream file(args[3], std::ios::binary);
  const std::string ca(std::istreambuf_iterator<char>{file}, {});
  Require(!ca.empty(), "test CA");
  V8Runtime host(environment.Acquire(), TestBindingPlan());
  TestPage direct, other, proxied, limited;
  Require(host.Run([&](auto& owner) {
    direct = MakeTestPage(owner);
    other = MakeTestPage(owner);
    proxied = MakeTestPage(owner);
    limited = MakeTestPage(owner);
    return ConfigureHttp(owner.runtime(), direct.profile, {{}, {}, 0, 154}) == 10 &&
           ConfigureHttp(owner.runtime(), direct.page, {}) == 1 &&
           ConfigureHttp(owner.runtime(), direct.profile, {{}, Bytes(ca)}) == 0 &&
           ConfigureHttp(owner.runtime(), direct.profile, {}) == 13 &&
           ConfigureHttp(owner.runtime(), other.profile, {}) == 0 &&
           ConfigureHttp(owner.runtime(), proxied.profile, {Bytes(proxy), Bytes(ca), 0, 149}) == 0 &&
           ConfigureHttp(owner.runtime(), limited.profile, {{}, {}, 3}) == 0;
  }), "configure profiles");
  std::unique_ptr<WebSession> dom;
  Require(host.Run([&](auto& owner) {
    const auto scheme = Bytes("https"), hostname = Bytes("127.0.0.1");
    AgentOrigin origin{1, 0, 0, scheme.data, scheme.len, hostname.data, hostname.len,
                       static_cast<std::uint16_t>(std::stoi(args[1]))};
    if (!owner.ReleaseRealm(direct.realm)) return false;
    direct.realm = owner.CreateRealm(direct.document, origin);
    auto context = owner.GetRealm(direct.realm);
    dom = std::make_unique<WebSession>(owner);
    const auto script = "const frame=document.createElement('iframe'); let loads=0;"
                        "frame.onload=()=>loads++;frame.src='" + https + "/body';"
                        "document.body.appendChild(frame);'queued'";
    return dom->Install(context) && WebSessionTestAccess::Evaluate(*dom, context, script.c_str(), "queued");
  }), "submit HTTPS iframe");
  for (int attempt = 0; attempt < 16; ++attempt) {
    TaskRun run{};
    Require(!host.RunOneTask(5000000000ULL, &run), "HTTPS iframe task");
    if (host.Run([&](auto& owner) {
      if (auto key = pyv8c_test_next_resource(owner.runtime())) dom->Resources().Deliver(key);
      return owner.Evaluate(owner.GetRealm(direct.realm), "loads").value == "1";
    })) break;
  }
  Require(host.Run([&](auto& owner) {
    const auto script = "loads===1 && frame.contentDocument.URL==='" + https + "/body' && "
                        "frame.contentDocument.body.textContent==='GET' && frame.contentWindow.parent===window";
    auto success = WebSessionTestAccess::Evaluate(*dom, owner.GetRealm(direct.realm), script.c_str(), "true");
    dom.reset();
    return success;
  }), "same-origin HTTPS iframe response");
  const auto connection = Fetch(host, direct, http + "/connection");
  Require(connection == Fetch(host, direct, http + "/connection") &&
          connection != Fetch(host, other, http + "/connection"), "pool partition");
  const auto body = "a\0\xff"sv;
  Require(Fetch(host, direct, https + "/body", 200, body) == body, "binary TLS POST");
  Require(Fetch(host, direct, http + "/redirect", 302).empty(), "redirect policy");
  Require(Fetch(host, direct, http + "/missing", 404) == "404", "HTTP error body");
  const auto echo = Fetch(host, direct, http + "/echo");
  Require(echo.find("snapshot") != std::string::npos && echo.find("cookie") == std::string::npos, "headers or implicit cookies");
  for (const auto& base : {http, https})
    Require(Fetch(host, proxied, base + "/gzip") == "compressed", "proxy and decoding");
  Request invalid(host, other, https + "/echo"), large(host, limited, http + "/gzip");
  invalid.Wait(host);
  large.Wait(host);
  Require(invalid.result.info.error == 15 && large.result.info.error == 2, "TLS rejection or body limit");
  auto check = [&](TestPage page, const std::string& path, std::string_view expected,
                   std::string_view payload = {}, int error = 0, ResponseMode mode = ResponseMode::Transport,
                   RedirectMode redirect = RedirectMode::Follow) {
    Request req(host, page, http + path, payload, 5000000000ULL, redirect, CredentialsMode::Include, mode);
    req.Wait(host);
    Require(req.result.info.error == error, path.c_str());
    if (error) return;
    auto response = HttpResponseView::Decode(req.result);
    Require(response && response->status == 200 && response->body == expected, path.c_str());
    if (!payload.empty()) Require(response->url == http + "/body", "final URL");
  };
  check(direct, "/post302", "GET", body);
  check(direct, "/post307", body, body);
  check(direct, "/loop", "", {}, 15);
  check(direct, "/redirect", "", {}, 15, ResponseMode::Transport, RedirectMode::Error);
  check(direct, "/jar", "session=local");
  check(other, "/read", "");
  check(direct, "/read", "session=local");
  check(direct, "/cors", "https://fixture.invalid", {}, 0, ResponseMode::Cors);
  check(direct, "/read", "", {}, 15, ResponseMode::Cors);
  check(direct, "/cors", "", {}, 15, ResponseMode::SameOrigin);
  int count = 0;
  auto await_count = [&](const char* path) {
    const auto end = std::chrono::steady_clock::now() + 3s;
    while (Fetch(host, direct, http + path) != std::to_string(count))
      Require(std::chrono::steady_clock::now() < end, path);
  };
  for (auto reason : {CancelReason::Explicit, CancelReason::DocumentReplaced, CancelReason::OwnerClosed,
                      CancelReason::Deadline, CancelReason::RuntimeClosed}) {
    const auto page = reason == CancelReason::OwnerClosed ? other : direct;
    Request pending(host, page, http + "/stall", {}, reason == CancelReason::Deadline ? 1000000000 : 5000000000ULL);
    ++count;
    await_count("/stall-count");
    if (reason == CancelReason::RuntimeClosed) Require(host.Close(), "runtime close");
    else if (reason != CancelReason::Deadline) {
      Require(host.Run([&](auto& owner) {
        if (reason == CancelReason::Explicit) return owner.CancelOperation(pending.load.operation) == 0;
        if (reason == CancelReason::OwnerClosed)
          return owner.CloseObject(other.profile) == 0 && owner.CloseObject(other.profile) == 0;
        return owner.ReplaceDocument(direct.document, &direct.document) == 0;
      }), "cancel request");
    }
    pending.Wait(host);
    Require(pending.result.info.reason == static_cast<std::uint32_t>(reason) &&
            pending.result.info.state == static_cast<std::uint32_t>(OperationState::Cancelled) &&
            pyv8c_port_finish(pending.load.dispatch.port, 0, nullptr, 0) == (reason == CancelReason::RuntimeClosed ? 4 : 13),
            "cancellation or late response");
    if (reason != CancelReason::RuntimeClosed) await_count("/stall-closed");
  }
  ResourceStats stats{};
  return !host.ResourceState(&stats) && !stats.active && !stats.cleanup_failures && stats.cancelled == 5 &&
         stats.started == stats.completed + stats.cancelled;
}
}
