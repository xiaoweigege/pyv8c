#include "support/web_session.h"
#include "engine/session.h"
#include <future>
#include "test_support.h"
#include "probe_abi.h"
#include <cstdio>
#include <cstdlib>
#include <semaphore>
#include <atomic>
#include <chrono>

static_assert(!std::is_copy_constructible_v<ResourceDispatcher>);
static_assert(!std::is_copy_assignable_v<ResourceDispatcher>);


namespace {
constexpr int closed = static_cast<int>(RuntimeStatus::Closed);
constexpr int invalid = static_cast<int>(RuntimeStatus::InvalidArgument);

void Check(bool ok, int line) {
  if (!ok) {
    std::fprintf(stderr, "Host queue check failed at line %d\n", line);
    std::abort();
  }
}
#define CHECK_HOST(expr) Check((expr), __LINE__)

extern "C" {
BrowserHost* pyv8c_test_browser();
std::uint32_t pyv8c_test_slot();
int pyv8c_test_owner(PageHost*, void*, int (*)(void*, EngineSession*, ObjectHandle, std::uint64_t), bool);
bool pyv8c_test_pending(PageHost*);
int pyv8c_test_signal(PageHost*);
int pyv8c_test_join(PageHost*);
bool pyv8c_test_queue_idle(CompletionQueue*);
}
struct OwnerView {
  V8Runtime* host;
  WebSession* web;
  ObjectHandle browser;
  std::uint64_t realm;
};
struct Fixture {
  BrowserHost* browser = pyv8c_test_browser();
  PageHost* endpoint = nullptr;
  std::uint64_t profile, page;
  OwnerView view{};
  Fixture() {
    HostReply reply{};
    CHECK_HOST(!nr_profile_create(browser, "test", "en", &reply) && !reply.status);
    profile = reply.object;
    nr_reply_free(&reply);
    CHECK_HOST(!nr_page_create(browser, profile, nullptr, 0, &endpoint, &reply) && !reply.status);
    page = reply.object;
    nr_reply_free(&reply);
  }
  ~Fixture() { Reset(); nr_browser_destroy(browser); }
  void Reset() { nr_page_destroy(std::exchange(endpoint, nullptr)); }
  int Close() { pyv8c_test_signal(endpoint); return pyv8c_test_join(endpoint); }
  template<class F> int Invoke(F work) {
    auto task = [&](EngineSession* engine, ObjectHandle root, std::uint64_t realm) {
      view = {&engine->host, engine->web.get(), root, realm};
      return engine->Enter(work);
    };
    return pyv8c_test_owner(endpoint, &task, [](void* data, EngineSession* e, ObjectHandle root, std::uint64_t realm) {
      return (*static_cast<decltype(task)*>(data))(e, root, realm);
    }, true);
  }
  template<class F> int Post(F& work) {
    return pyv8c_test_owner(endpoint, &work, [](void* data, EngineSession*, ObjectHandle, std::uint64_t) {
      (*static_cast<F*>(data))(); return 0;
    }, false);
  }
};

void TimerFired(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto* signal = static_cast<std::binary_semaphore*>(
      info.Data().As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault));
  signal->release();
}
void HostCommandsYieldToRuntimeTasks() {
  Fixture group;
  std::binary_semaphore owner_entered(0), release_owner(0), timer_fired(0), commands_drained(0);
  std::atomic<int> commands_run{0};
  int invoke_status = invalid;
  std::jthread blocker([&] {
    invoke_status = group.Invoke([&] {
      auto context = group.view.host->GetRealm(group.view.realm);
      v8::Context::Scope scope(context);
      auto data = v8::External::New(group.view.host->isolate(), &timer_fired,
                                   v8::kExternalPointerTypeTagDefault);
      auto callback = v8::Function::New(context, TimerFired, data).ToLocalChecked();
      if (!context->Global()->Set(context,
              v8::String::NewFromUtf8Literal(group.view.host->isolate(), "timerSignal"), callback)
               .FromMaybe(false) ||
          !WebSessionTestAccess::Evaluate(*group.view.web, context, "setTimeout(timerSignal, 0); 'armed'",
                                         "armed"))
        return invalid;
      owner_entered.release();
      release_owner.acquire();
      return 0;
    });
  });
  owner_entered.acquire();
  constexpr int count = 64;
  auto command = [&] {
    if (commands_run.fetch_add(1, std::memory_order_relaxed) + 1 == count)
      commands_drained.release();
  };
  for (int i = 0; i < count; ++i) CHECK_HOST(group.Post(command) == 0);
  release_owner.release();
  CHECK_HOST(timer_fired.try_acquire_for(std::chrono::seconds(2)));
  CHECK_HOST(commands_run.load(std::memory_order_relaxed) < count);
  CHECK_HOST(commands_drained.try_acquire_for(std::chrono::seconds(2)));
  blocker.join();
  CHECK_HOST(invoke_status == 0);
  group.Reset();  // Only the directory lease remains until Browser close.
  CHECK_HOST(nr_browser_close(group.browser) == 0);
}

void RealmCleanup() {
  Fixture group;
  auto [endpoint, page] = std::pair(group.endpoint, group.page);
  HostReply reply{};
  std::vector<std::uint64_t> retired;
  auto check_retired = [&] {
    for (auto id : retired) {
      auto* runtime = group.view.host->runtime();
      std::uint64_t count = 0;
      TimerReply clock{};
      CHECK_HOST(!pyv8c_test_realm_closes(runtime, id, &count) && count == 1);
      CHECK_HOST(pyv8c_timer(runtime, TimerOp::Now, id, 0, &clock) ==
                 static_cast<int>(RuntimeStatus::StaleDocument));
    }
  };
  auto add_frame = [&](bool remove) {
    CHECK_HOST(group.Invoke([&] {
      check_retired();
      auto realm = group.view.realm;
      auto context = group.view.host->GetRealm(realm);
      auto& web = *group.view.web;
      CHECK_HOST(WebSessionTestAccess::NoCallbacks(web));
      CHECK_HOST(WebSessionTestAccess::Evaluate(web, context,
          "var f = document.createElement('iframe'); document.body.appendChild(f);"
          "new f.contentWindow.MutationObserver(()=>{}).observe(f.contentDocument.body,{attributes:true});"
          "f.contentWindow.addEventListener('tick',()=>{});"
          "f.contentWindow.setTimeout(() => {}, 60000); 'ok'", "ok"));
      CHECK_HOST(WebSessionTestAccess::Observers(web) == 1);
      WebSession::Navigation frames(&web, {NavigationOp::ChildRealms, 0, realm});
      CHECK_HOST(!frames.status && frames.count == 1);
      retired.push_back(frames.children[0]);
      if (remove) {
        CHECK_HOST(WebSessionTestAccess::Evaluate(web, context, "document.body.removeChild(f); 'ok'", "ok"));
        CHECK_HOST(WebSessionTestAccess::NoCallbacks(web));
        check_retired();
      } else {
        retired.push_back(realm);
      }
      return 0;
    }) == 0);
  };
  for (int i = 0; i < 5; ++i) {
    add_frame(true);
    CHECK_HOST(group.Invoke([&] {
      auto& web = *group.view.web;
      CHECK_HOST(WebSessionTestAccess::Evaluate(web, group.view.host->GetRealm(group.view.realm),
          "f=null; new MutationObserver(()=>{}).observe(document.body,{attributes:true}); 'ok'", "ok"));
      CHECK_HOST(WebSessionTestAccess::Observers(web) == 1);
      return 0;
    }) == 0);
    CHECK_HOST(!nr_document_replace(endpoint, page, &reply) && !reply.status);
    nr_reply_free(&reply);
  }
  add_frame(false);
  HostOperation* navigation = nullptr;
  CHECK_HOST(!nr_navigation_submit(endpoint, page, "about:blank", 0, &navigation));
  CHECK_HOST(!nr_operation_wait(navigation, 5'000'000'000ULL, &reply) && !reply.status);
  nr_reply_free(&reply);
  nr_operation_destroy(navigation);
  add_frame(false);
  CHECK_HOST(!nr_document_replace(endpoint, page, &reply) && !reply.status);
  nr_reply_free(&reply);
  add_frame(false);
  CHECK_HOST(group.Invoke([&] {
    CHECK_HOST(!group.view.host->CloseObject(group.view.browser));
    CHECK_HOST(group.view.web->Close() && group.view.web->Close());
    check_retired();
    CHECK_HOST(WebSessionTestAccess::NoCallbacks(*group.view.web));
    CHECK_HOST(WebSessionTestAccess::Handles(*group.view.web) == 0);
    const auto nodes = group.view.web->Stats();
    CHECK_HOST(group.view.host->RealmCount() == 0 && nodes.size() == 3 &&
               nodes[0] == nodes[1] && !nodes[2]);
    return 0;
  }) == 0);
  CHECK_HOST(nr_page_close(group.browser, group.profile, endpoint) == 0);
  CHECK_HOST(nr_browser_close(group.browser) == 0);
}

void FailedMountRollsBack() {
  Fixture group;
  // Use a real configurable slot with malformed JSON to fail inside V8 mount.
  HostReply reply{};
  PageHost* failed = nullptr;
  ExtensionEntry bad{"{", nullptr, nullptr, nullptr, pyv8c_test_slot()};
  CHECK_HOST(nr_page_create(group.browser, group.profile, &bad, 1, &failed, &reply) == 255);
  CHECK_HOST(!failed);
  CHECK_HOST(!nr_page_create(group.browser, group.profile, nullptr, 0, &failed, &reply));
  CHECK_HOST(!nr_page_close(group.browser, group.profile, failed));
  nr_page_destroy(failed);
  nr_reply_free(&reply);
  CHECK_HOST(!nr_browser_close(group.browser));
}

void CleanupFailure() {
  Fixture group;
  CHECK_HOST(group.Invoke([&] {
    WebSessionTestAccess::FailCleanup(*group.view.web);
    return 0;
  }) == 0);
  CHECK_HOST(group.Close() == 255 && group.Close() == 255);
}

void CloseWithBlockedOwner() {
  Fixture group;

  std::binary_semaphore entered(0), release(0);
  auto block = [&] {
    entered.release();
    release.acquire();
  };
  CHECK_HOST(group.Post(block) == 0);
  entered.acquire();
  auto invoke = std::async(std::launch::async, [&] {
    return group.Invoke([] { return 0; });
  });
  while (!pyv8c_test_pending(group.endpoint)) std::this_thread::yield();
  CompletionQueue* queue = nullptr;
  CHECK_HOST(!nr_completion_create(&queue));
  HostOperation *operation = nullptr;
  // A queued cancellation must settle before either owner release or shutdown.
  CHECK_HOST(!nr_evaluate(group.endpoint, 0, "0", 0, &operation));
  CHECK_HOST(!nr_operation_subscribe(operation, queue, 2));
  CHECK_HOST(nr_operation_subscribe(operation, queue, 3) ==
             static_cast<int>(RuntimeStatus::AlreadySettled));
  std::uint64_t key{};
  HostReply reply{};
  CHECK_HOST(nr_operation_wait(operation, 0, &reply) == static_cast<int>(RuntimeStatus::Pending));
  CHECK_HOST(!nr_operation_cancel(operation) && !nr_operation_cancel(operation));
  CHECK_HOST(!nr_completion_wait(queue, &key) && key == 2);
  CHECK_HOST(nr_operation_wait(operation, 0, &reply) == closed);
  nr_operation_destroy(operation);
  CHECK_HOST(pyv8c_test_queue_idle(queue));

  // A late setup failure may only release the last token, never touch a dead queue handle.
  CompletionQueue* transient = nullptr;
  CHECK_HOST(!nr_completion_create(&transient));
  CHECK_HOST(!nr_evaluate(group.endpoint, 0, "0", 0, &operation));
  CHECK_HOST(!nr_operation_subscribe(operation, transient, 4));
  nr_completion_close(transient);
  nr_completion_destroy(transient);
  nr_operation_destroy(operation);


  CHECK_HOST(nr_evaluate(group.endpoint, 0, "0", 0, &operation) == 0);
  CHECK_HOST(nr_operation_subscribe(operation, queue, 1) == 0);
  CHECK_HOST(pyv8c_test_signal(group.endpoint) == 0);
  CHECK_HOST(invoke.get() == closed);
  CHECK_HOST(group.Invoke([] { return 0; }) == closed);
  CHECK_HOST(nr_completion_wait(queue, &key) == 0 && key == 1);
  CHECK_HOST(nr_operation_wait(operation, 0, &reply) == closed);
  nr_operation_destroy(operation);
  auto closing = std::async(std::launch::async, [&] { return group.Close(); });
  release.release();
  CHECK_HOST(group.Close() == 0 && closing.get() == 0);
  CHECK_HOST(pyv8c_test_queue_idle(queue));
  nr_completion_destroy(queue);
}
}

int main() {

  CHECK_HOST(nr_initialize(".") == 0);
  HostCommandsYieldToRuntimeTasks();
  RealmCleanup();
  FailedMountRollsBack();
  CleanupFailure();
  CloseWithBlockedOwner();
  CHECK_HOST(nr_shutdown() == 0);
}
