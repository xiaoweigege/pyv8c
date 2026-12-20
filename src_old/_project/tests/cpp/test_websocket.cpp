#include "test_support.h"
#include <chrono>
#include <fstream>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>

namespace pyv8c::tests {
namespace {
using namespace std::literals;
void Check(bool ok, const char* message) {
  if (!ok) throw std::runtime_error(message);
}
ResourceBytes Bytes(std::string_view text) {
  return {reinterpret_cast<const std::uint8_t*>(text.data()), text.size()};
}
struct Socket {
  V8Runtime& host;
  const std::thread::id owner = std::this_thread::get_id();
  ResourceLoadReply load{};
  OperationReply result{};
  std::vector<std::pair<SocketEvent, std::string>> events;
  bool valid = true;
  static void Notify(void* context, OperationHandle ticket, SocketEvent kind, ResourceBytes bytes) noexcept {
    auto& self = *static_cast<Socket*>(context);
    self.valid &= self.owner == std::this_thread::get_id() && ticket.runtime == self.load.operation.runtime &&
                  ticket.id == self.load.operation.id;
    self.events.emplace_back(kind, std::string(reinterpret_cast<const char*>(bytes.data), bytes.len));
  }
  Socket(V8Runtime& host, TestPage page, const std::string& url, std::uint64_t budget = 5000000000ULL, std::string_view source = {})
      : host(host) {
    Check(host.Run([&](auto& entered) {
      std::uint64_t now;
      if (entered.OperationTime(&now)) return false;
      const OperationOptions options{page.page, page.document, now + budget, nullptr, 0,
          static_cast<std::uint32_t>(OperationKind::Resource), kOperationDocumentBound};
      const ResourceHeader headers[] = {{Bytes("Origin"), Bytes("https://fixture.invalid")},
          {Bytes("Cookie"), Bytes("session=local")}, {Bytes("Sec-WebSocket-Protocol"), Bytes("probe, alternate")}};
      const bool managed = !source.empty();
      const ResourceRequestView request{Bytes(url), Bytes("GET"), managed ? &headers[2] : headers,
          managed ? 1u : 3u, {}, Bytes(source), RedirectMode::Manual,
          managed ? CredentialsMode::Include : CredentialsMode::Explicit};
      return !pyv8c_websocket_start(entered.runtime(), &options, &request, Notify, this, &load);
    }), "socket submission");
  }
  Socket(const Socket&) = delete;
  ~Socket() {
    host.Run([&](auto& entered) { entered.CancelOperation(load.operation); return true; });
    pyv8c_operation_reply_free(&result);
    pyv8c_port_destroy(load.dispatch.port);
    pyv8c_waiter_destroy(load.dispatch.waiter);
  }
  void Pump() {
    TaskRun task{};
    Check(!host.RunOneTask(6000000000ULL, &task) && task != TaskRun::Idle && valid, "owner delivery");
  }
  void Open() {
    Check(events.empty() && host.Run([&](auto& entered) {
      return pyv8c_websocket_send(entered.runtime(), load.operation, SocketEvent::Text, {}) == 12;
    }), "send before open");
    Pump();
    Check(events.size() == 1 && events[0] == std::pair(SocketEvent::Open, "probe"s), "open protocol");
    Check(host.Run([&](auto& entered) {
      OperationInfo info{};
      return !entered.InspectOperation(load.operation, &info) && !info.deadline_ns && !info.state;
    }), "handshake deadline must expire only during handshake");
  }
  void Exchange(SocketEvent kind, std::string_view input, std::string_view output) {
    const auto count = events.size();
    Check(host.Run([&](auto& entered) { return !pyv8c_websocket_send(entered.runtime(), load.operation, kind, Bytes(input)); }), "send");
    Pump();
    Check(events.size() == count + 1 && events.back().first == kind && events.back().second == output, "message");
  }
  void Queue(std::string_view command, std::uint64_t expected) {
    Check(host.Run([&](auto& entered) {
      return !pyv8c_websocket_send(entered.runtime(), load.operation, SocketEvent::Text, Bytes(command));
    }), "queue send");
    const auto end = std::chrono::steady_clock::now() + 3s;
    SchedulerStats stats{};
    do {
      Check(host.Run([&](auto& entered) { return !entered.SchedulerState(&stats); }), "queue stats");
      Check(std::chrono::steady_clock::now() < end, "missing queued messages");
      std::this_thread::yield();
    } while (stats.queued < expected);
    Check(stats.queued == expected, "unexpected queue size");
  }
  void Burst() {
    const auto count = events.size();
    Queue("burst", 16);
    Check(events.size() == count, "callback outside owner task");
    for (int i = 0; i < 40; ++i) {
      Pump();
      Check(events.size() == count + i + 1 && events.back() == std::pair(SocketEvent::Text, std::to_string(i)),
            "out of order or dropped frame");
    }
  }
  void Close(bool timeout = false) {
    Check(host.Run([&](auto& entered) {
      std::uint64_t now;
      return !entered.OperationTime(&now) && pyv8c_websocket_close(entered.runtime(), load.operation, 1006, {}, 0) == 1 &&
             !pyv8c_websocket_close(entered.runtime(), load.operation, 1000, Bytes("bye"), timeout ? now + 500000000 : 0) &&
             pyv8c_websocket_send(entered.runtime(), load.operation, SocketEvent::Text, {}) == 4;
    }), "close");
  }
  void Wait(CancelReason reason = CancelReason::None, int error = 0) {
    int status;
    while ((status = pyv8c_waiter_take(load.dispatch.waiter, 0, &result)) == 12) Pump();
    Check(!status && valid && result.info.reason == static_cast<std::uint32_t>(reason), "waiter result");
    if (reason != CancelReason::None) {
      Check(result.info.state == 3 && events.size() <= 1 && pyv8c_port_finish(load.dispatch.port, 0, nullptr, 0) != 0,
            "cancelled connection delivered an event");
    } else if (error) {
      Check(result.info.error == error && events.size() >= 2 && events[events.size()-2].first == SocketEvent::Error &&
            events.back() == std::pair(SocketEvent::Close, ""s), "failure sequence");
    } else {
      Check(result.info.state == 1 && events.back() == std::pair(SocketEvent::Close, "\xe8\x03" "bye"s), "clean close");
    }
  }
};
}

bool ExerciseWebSocket(V8Platform& environment, char** args) {
  const auto ws = "ws://127.0.0.1:"s + args[0];
  const auto wss = "wss://127.0.0.1:"s + args[1];
  const auto proxy = "http://probe:secret@127.0.0.1:"s + args[2];
  std::ifstream file(args[3], std::ios::binary);
  const std::string ca(std::istreambuf_iterator<char>{file}, {});
  V8Runtime host(environment.Acquire(), TestBindingPlan());
  TestPage direct, proxied, untrusted;
  Check(host.Run([&](auto& entered) {
    direct = MakeTestPage(entered);
    proxied = MakeTestPage(entered);
    untrusted = MakeTestPage(entered);
    return !ConfigureHttp(entered.runtime(), direct.profile, {{}, Bytes(ca)}) &&
           !ConfigureHttp(entered.runtime(), proxied.profile, {Bytes(proxy), Bytes(ca), 0, 149}) &&
           !ConfigureHttp(entered.runtime(), untrusted.profile, {});
  }), "configure socket partitions");
  for (auto page : {direct, proxied}) {
    for (const auto& url : {ws, wss}) {
      const bool managed = url == wss;
      const auto tls = "https://127.0.0.1:"s + args[1];
      if (managed) CheckCookieResponse(host, page, tls + "/jar", "session=local");
      Socket socket(host, page, url + (managed ? "/managed" : "/ws"), 5000000000ULL, managed ? tls : "");
      socket.Open();
      socket.Exchange(SocketEvent::Text, "hello", "hello");
      socket.Exchange(SocketEvent::Binary, "\0\xff"sv, "\0\xff"sv);
      socket.Exchange(SocketEvent::Text, "fragment", "fragmented");
      socket.Exchange(SocketEvent::Text, "ping-me", "pong-ok");
      socket.Burst();
      socket.Close();
      socket.Wait();
      if (managed) CheckCookieResponse(host, page, tls + "/read", "handshake=received; session=local");
    }
  }
  Socket(host, untrusted, wss + "/ws").Wait(CancelReason::None, 15);
  Socket(host, direct, ws + "/redirect").Wait(CancelReason::None, 15);
  Socket(host, direct, ws + "/missing").Wait(CancelReason::None, 15);
  Socket(host, direct, ws + "/stall", 500000000).Wait(CancelReason::Deadline);
  {
    Socket peer(host, direct, ws + "/peer-close");
    peer.Open();
    peer.Wait();
    Socket broken(host, direct, ws + "/break");
    broken.Open();
    broken.Wait(CancelReason::None, 15);
    Socket ignored(host, direct, ws + "/ignore-close");
    ignored.Open();
    ignored.Close(true);
    ignored.Wait(CancelReason::Deadline);
  }
  for (auto reason : {CancelReason::Explicit, CancelReason::DocumentReplaced, CancelReason::OwnerClosed,
                      CancelReason::RuntimeClosed}) {
    Socket pending(host, reason == CancelReason::OwnerClosed ? proxied : direct, wss + "/ws");
    pending.Open();
    pending.Queue("discard", 1);
    if (reason == CancelReason::RuntimeClosed) Check(host.Close(), "runtime shutdown");
    else Check(host.Run([&](auto& entered) {
      if (reason == CancelReason::Explicit) return !entered.CancelOperation(pending.load.operation);
      if (reason == CancelReason::OwnerClosed) return !entered.CloseObject(proxied.profile);
      return !entered.ReplaceDocument(direct.document, &direct.document);
    }), "socket lifecycle cancellation");
    pending.Wait(reason);
  }
  ResourceStats stats{};
  return !host.ResourceState(&stats) && !stats.active && !stats.cleanup_failures && stats.cancelled == 6 &&
         stats.completed + stats.cancelled == stats.started;
}
}
