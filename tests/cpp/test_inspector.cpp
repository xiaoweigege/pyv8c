#include "test_support.h"
#include <iostream>
#include <thread>

namespace pyv8c::tests {
bool ExerciseInspector(V8Platform& environment) {
  for (int round = 0; round < 5; ++round) {
    V8Runtime host(environment.Acquire(), TestBindingPlan());
    std::shared_ptr<InspectorControl> inspector;
    ExecutionControl* close = nullptr;
    TestPage page;
    if (!host.Run([&](auto& owner) {
      page = MakeTestPage(owner);
      inspector = owner.EnableInspector()->control();
      return owner.CreateExecutionControl(&close) == 0;
    })) return false;
    // No controller resumes this pause. The shared watchdog must unblock it,
    // then disarm before the next pause on the same Isolate.
    if (!host.Run([&](auto& owner) {
      auto* debugger = owner.EnableInspector();
      debugger->PauseNext();
      std::uint64_t now = 0;
      if (owner.OperationTime(&now)) return false;
      const auto expired = owner.Evaluate(page.realm, "21*2", now + 100'000'000);
      return expired.status == static_cast<int>(RuntimeStatus::TimedOut) &&
             owner.Evaluate(page.realm, "21*2").value == "42";
    })) return false;
    for (bool closing : {false, true}) {
      std::cerr << "Inspector fixture round=" << round << " closing=" << closing << '\n';
      bool paused = false;
      std::thread controller([&] {
        paused = inspector->WaitPaused(std::chrono::seconds(2));
        if (closing) pyv8c_execution_request_close(close); else inspector->Resume();
      });
      ExecutionResult result;
      host.Run([&](auto& owner) {
        owner.EnableInspector()->PauseNext();
        std::uint64_t now = 0; owner.OperationTime(&now);
        result = owner.Evaluate(page.realm, "21*2", now + 3'000'000'000);
        return true;
      });
      controller.join();
      if (!paused || (!closing && (result.status || result.value != "42")) ||
          (closing && result.state != ExecutionState::Terminated)) {
        std::cerr << "Inspector pause/resume/close fixture failed\n"; return false;
      }
    }
    pyv8c_execution_control_destroy(close);
    if (!host.Close()) return false;
  }
  return true;
}
}
