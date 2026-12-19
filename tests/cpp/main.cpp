#include <iostream>

#include "embedder/v8_platform.h"
#include "embedder/abi_validation.h"
#include "test_support.h"

int main(int argc, char** argv) {
  if (!pyv8c::tests::NoPythonModulesLoaded()) return 6;
  try {
    V8Platform environment(argc > 0 ? argv[0] : nullptr);
    if (argc == 6) {
      const std::string_view mode(argv[1]);
      const bool passed = mode == "--http" ? pyv8c::tests::ExerciseHttp(environment, argv + 2)
          : mode == "--websocket" && pyv8c::tests::ExerciseWebSocket(environment, argv + 2);
      if (!passed || !environment.Close()) return 2;
      std::cout << R"({"passed":true})" << '\n';
      return 0;
    }
    if (!pyv8c::tests::ExerciseHosts(environment)) return 2;
    if (!pyv8c::tests::ExerciseDispatch(environment)) return 2;
    if (!pyv8c::tests::ExerciseResources(environment)) return 2;
    if (!pyv8c::tests::ExerciseExecution(environment)) return 2;
    if (!pyv8c::tests::ExerciseAgents(environment)) return 2;
    if (!pyv8c::tests::ExerciseRejections(environment)) return 2;
    if (!pyv8c::tests::ExerciseInspector(environment)) return 2;
    if (!pyv8c::tests::ExerciseCommands(environment)) return 2;
    if (!pyv8c::tests::ExerciseInterrupts(environment)) return 2;
    if (!environment.Close() || !environment.Close()) return 3;
    try {
      V8Runtime closed_environment(environment.Acquire(), TestBindingPlan());
      return 4;
    } catch (const std::logic_error&) {
    }
    // Reinitializing V8 after disposal is forbidden by the embedding API.
    try {
      V8Platform duplicate(argc > 0 ? argv[0] : nullptr);
      return 4;
    } catch (const std::logic_error&) {
    }
    if (!pyv8c::tests::NoPythonModulesLoaded()) return 6;
    std::cout << "V8-C++-Rust:realms-gc-close-owner-ok\n";
    return 0;
  } catch (const InitializationError& error) {
    std::cerr << error.what() << '\n';
    return error.status();
  } catch (const std::exception& error) {
    std::cerr << "Native host failed: " << error.what() << '\n';
    return 2;
  }
}
