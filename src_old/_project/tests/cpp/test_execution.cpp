#include "test_support.h"
#include "web/web_session.h"
#include <iostream>
#include <thread>

namespace pyv8c::tests {
namespace {
bool Value(V8Runtime& host, v8::Local<v8::Context> context, const char* script, const char* expected) {
  const auto result = host.Evaluate(context, script);
  if (result.state == ExecutionState::Completed && result.value == expected && result.operation.id) return true;
  std::cerr << "Execution assertion failed: status=" << result.status << " value=" << result.value
            << " error=" << result.error << " expected=" << expected << '\n'; { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
}
void Nested(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto* host = static_cast<V8Runtime*>(info.Data().As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault));
  const auto rejected = host->Evaluate(info.GetIsolate()->GetCurrentContext(), "globalThis.unexpected = true");
  info.GetReturnValue().Set(rejected.state == ExecutionState::Rejected && rejected.operation.id == 0);
}
void Stop(const v8::FunctionCallbackInfo<v8::Value>& info) {
  info.GetIsolate()->TerminateExecution();
}
struct Navigation { V8Runtime* host; DocumentToken token; };
void Replace(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto* nav = static_cast<Navigation*>(info.Data().As<v8::External>()->Value(v8::kExternalPointerTypeTagDefault));
  DocumentToken next{};
  info.GetReturnValue().Set(nav->host->ReplaceDocument(nav->token, &next) == 0);
}
bool ExerciseEntry(V8Runtime& host) {
  return host.Run([&](auto& entered) {
    const auto page = MakeTestPage(entered);
    TestPage sibling;
    sibling.browser = page.browser;
    sibling.profile = page.profile;
    AgentOrigin inherited{};
    inherited.kind = 2;
    inherited.inherit_realm = page.realm;
    if (entered.CreatePage(sibling.profile, &sibling.page) != 0 ||
        entered.CurrentDocument(sibling.page, &sibling.document) != 0 ||
        !(sibling.realm = entered.CreateRealm(sibling.document, inherited))) return false;
    auto context = entered.GetRealm(page.realm);
    auto other = entered.GetRealm(sibling.realm);
    WebSession dom(entered);
    if (!dom.Install(context)) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
    v8::Context::Scope scope(context);
    auto data = v8::External::New(entered.isolate(), &entered, v8::kExternalPointerTypeTagDefault);
    if (!context->Global()->Set(context, v8::String::NewFromUtf8Literal(entered.isolate(), "nested"),
        v8::Function::New(context, Nested, data).ToLocalChecked()).FromMaybe(false) ||
        !context->Global()->Set(context, v8::String::NewFromUtf8Literal(entered.isolate(), "stopExecution"),
        v8::Function::New(context, Stop).ToLocalChecked()).FromMaybe(false)) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
    if (!Value(entered, context,
        "globalThis.order=[]; Promise.resolve().then(()=>{order.push('p'); Promise.resolve().then(()=>order.push('nested'));});"
        "new MutationObserver(()=>order.push('mutation')).observe(document.body,{attributes:true});"
        "document.body.id='changed'; order.push('script'); 'queued'", "queued") ||
        !Value(entered, context, "order.join(',')", "script,p,mutation,nested") ||
        !Value(entered, context, "String(nested())+':'+typeof unexpected", "true:undefined")) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
    // Explicit creator-origin inheritance makes these Contexts one Agent.
    if (entered.AgentForContext(context) != entered.AgentForContext(other)) return false;
    if (!Value(entered, other, "globalThis.crossCount=0; globalThis.scheduleCross=()=>Promise.resolve().then(()=>crossCount++); 'ready'", "ready")) return false;
    v8::Local<v8::Value> cross;
    if (!other->Global()->Get(other, v8::String::NewFromUtf8Literal(entered.isolate(), "scheduleCross")).ToLocal(&cross) ||
        !context->Global()->Set(context, v8::String::NewFromUtf8Literal(entered.isolate(), "scheduleCross"), cross).FromMaybe(false) ||
        !Value(entered, context, "scheduleCross(); 'scheduled'", "scheduled") ||
        !Value(entered, other, "String(crossCount)", "1")) return false;
    const auto syntax = entered.Evaluate(context, "let = ;");
    const auto runtime = entered.Evaluate(context, "Promise.resolve().then(()=>globalThis.cleaned=true); throw Error('expected')");
    if (syntax.state != ExecutionState::Exception || syntax.error.empty() || runtime.state != ExecutionState::Exception ||
        runtime.error.find("expected") == std::string::npos || !Value(entered, context, "String(cleaned)", "true")) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
    bool wrong_owner = false;
    std::thread foreign([&] {
      const auto result = entered.Evaluate(v8::Local<v8::Context>(), "'wrong'");
      wrong_owner = result.state == ExecutionState::Rejected && result.status == static_cast<int>(RuntimeStatus::WrongThread);
    }); foreign.join();
    if (!wrong_owner) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
    const auto distant = entered.Evaluate(context, "'distant'", UINT64_MAX);
    if (distant.state != ExecutionState::Completed || distant.value != "distant") return false;
    for (int round = 0; round < 5; ++round) {
      std::uint64_t now = 0;
      entered.OperationTime(&now);
      const auto natural = entered.Evaluate(context, "'natural'", now + 20'000'000);
      entered.OperationTime(&now);
      const auto next_operation = entered.Evaluate(context,
          "(()=>{const until=Date.now()+40; while(Date.now()<until){}; return 'next'})()", now + 500'000'000);
      if (natural.state != ExecutionState::Completed || next_operation.state != ExecutionState::Completed) return false;
      if (entered.OperationTime(&now) != 0) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
      const auto expired = entered.Evaluate(context, "globalThis.shouldNotRun=true", now);
      if (expired.state != ExecutionState::Rejected || expired.status != static_cast<int>(RuntimeStatus::TimedOut) ||
          expired.operation.id || !Value(entered, context, "typeof shouldNotRun", "undefined")) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
      for (const auto* script : {"while(true){}", "Promise.resolve().then(function spin(){Promise.resolve().then(spin)}); 'scheduled'",
                                "(()=>{const target=document.createElement('div');"
                                "new MutationObserver((r,self)=>{self.disconnect();while(true){}})"
                                ".observe(target,{attributes:true});target.id='spin'})()",
                                "({toString(){while(true){}}})",
                                "(()=>{const bus=new EventTarget();"
                                "bus.addEventListener('spin',()=>{while(true){}});"
                                "bus.addEventListener('spin',()=>globalThis.afterSpin=true);"
                                "bus.dispatchEvent(new Event('spin'));})()"}) {
        entered.OperationTime(&now);
        const auto terminated = entered.Evaluate(context, script, now + 30'000'000);
        if (terminated.state != ExecutionState::Terminated || terminated.status != static_cast<int>(RuntimeStatus::TimedOut) ||
            !terminated.operation.id || !terminated.value.empty() || !Value(entered, context, "'recovered'", "recovered") ||
            !Value(entered, other, "'sibling'", "sibling")) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
      }
      if (!Value(entered, context, "typeof afterSpin", "undefined")) return false;
      // A termination without a matched budget remains a visible failure.
      const auto unknown = entered.Evaluate(context, "stopExecution(); while(true){}; globalThis.afterStop=true");
      if (unknown.state != ExecutionState::Terminated || unknown.status != static_cast<int>(RuntimeStatus::Panic) ||
          !Value(entered, context, "typeof afterStop", "undefined")) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
    }
    Navigation nav{&entered, page.document};
    if (!context->Global()->Set(context, v8::String::NewFromUtf8Literal(entered.isolate(), "replaceDocument"),
        v8::Function::New(context, Replace, v8::External::New(entered.isolate(), &nav, v8::kExternalPointerTypeTagDefault)).ToLocalChecked()).FromMaybe(false)) return false;
    const auto replaced = entered.Evaluate(context, "replaceDocument(); 'must not deliver success'");
    if (replaced.state != ExecutionState::Rejected || replaced.status != static_cast<int>(RuntimeStatus::StaleDocument) || !replaced.value.empty()) return false;
    const auto stale = entered.Evaluate(context, "'stale'");
    if (stale.state != ExecutionState::Rejected || stale.status != static_cast<int>(RuntimeStatus::StaleDocument) || stale.operation.id) { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
    OperationStats operations{};
    if (entered.OperationsState(&operations) != 0 || operations.pending || operations.terminal || operations.submitted != operations.consumed)
      { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
    return entered.CloseObject(page.browser) == 0 && entered.CloseObject(sibling.browser) == 0;
  });
}
}
bool ExerciseExecution(V8Platform& environment) {
  V8Runtime host(environment.Acquire(), TestBindingPlan());
  const auto outside = host.Evaluate(v8::Local<v8::Context>(), "'outside'");
  if (outside.state != ExecutionState::Rejected || outside.operation.id || !ExerciseEntry(host)) {
    std::cerr << "Execution boundary fixture failed\n"; { std::cerr << "execution check failed at line " << __LINE__ << '\n'; return false; }
  }
  return host.Close();
}
}
