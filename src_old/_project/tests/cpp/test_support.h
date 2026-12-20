#pragma once
#include "idl/plan_view.h"
extern "C" idl_abi::WindowPlan pyv8c_test_window_plan();
inline window_plan::BindingPlanView TestBindingPlan() { return window_plan::BindingPlanView(pyv8c_test_window_plan()); }
#include "v8.h"
#include "runtime/v8_runtime.h"
namespace pyv8c::tests {
inline int ConfigureHttp(Runtime* runtime, ObjectHandle profile, const HttpOptions& options) {
  return pyv8c_http_configure(runtime, profile, &options);
}
struct TestPage {
  ObjectHandle browser{}, profile{}, page{};
  DocumentToken document{};
  std::uint64_t realm = 0;
};
TestPage MakeTestPage(V8Runtime&);
bool NoPythonModulesLoaded();
bool ExerciseRealm(v8::Isolate*, v8::Local<v8::Context>, const char*);
bool ExerciseOwnership(V8Runtime&, v8::Isolate*, v8::Local<v8::Context>, v8::Local<v8::Context>);
bool ExerciseDom(V8Runtime&, v8::Isolate*, v8::Local<v8::Context>);
bool ExerciseSharedHost(V8Runtime&, v8::Isolate*);
bool ExerciseHosts(V8Platform&);
bool ExerciseLifecycle(V8Runtime&);
bool ExerciseOperations(V8Runtime&);
bool ExerciseWrapperFailure(V8Runtime&);
bool ExerciseDispatch(V8Platform&);
bool ExerciseWebSocket(V8Platform&, char**);
void CheckCookieResponse(V8Runtime&, TestPage, std::string_view, std::string_view);
bool ExerciseHttp(V8Platform&, char**);
bool ExerciseResources(V8Platform&);
bool ExerciseExecution(V8Platform&);
bool ExerciseCommands(V8Platform&);
bool ExerciseInterrupts(V8Platform&);
bool ExerciseAgents(V8Platform&);
bool ExerciseRejections(V8Platform&);
bool ExerciseInspector(V8Platform&);
}
