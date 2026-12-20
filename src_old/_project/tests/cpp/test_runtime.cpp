#include "probe_abi.h"
#include <iostream>
#include <memory>
#include <thread>
#include <string>
#include "runtime_abi.h"
#include "support/counter_session.h"
#include "test_support.h"
namespace pyv8c::tests {
void AddFromRust(const v8::FunctionCallbackInfo<v8::Value>& info) {
  auto* isolate = info.GetIsolate();
  if (info.Length() != 2 || !info[0]->IsInt32() || !info[1]->IsInt32()) {
    isolate->ThrowException(v8::Exception::TypeError(
        v8::String::NewFromUtf8Literal(isolate, "addNative expects two int32 values")));
    return;
  }

  std::int32_t result = 0;
  const auto status = pyv8c_runtime_add_i32(info[0].As<v8::Int32>()->Value(),
                                             info[1].As<v8::Int32>()->Value(),
                                             &result);
  if (status != 0) {
    isolate->ThrowException(v8::Exception::Error(
        v8::String::NewFromUtf8Literal(isolate, "Rust runtime operation failed")));
    return;
  }
  info.GetReturnValue().Set(v8::Integer::New(isolate, result));
}

bool InstallNativeFunction(v8::Isolate* isolate, v8::Local<v8::Context> context) {
  auto name = v8::String::NewFromUtf8Literal(isolate, "addNative");
  auto function = v8::Function::New(context, AddFromRust);
  return !function.IsEmpty() &&
         context->Global()->Set(context, name, function.ToLocalChecked()).FromMaybe(false);
}

bool RunString(v8::Isolate* isolate, v8::Local<v8::Context> context, const char* source,
               const std::string& expected) {
  v8::TryCatch try_catch(isolate);
  auto source_string = v8::String::NewFromUtf8(isolate, source).ToLocalChecked();
  v8::Local<v8::Script> script;
  if (!v8::Script::Compile(context, source_string).ToLocal(&script)) return false;
  v8::Local<v8::Value> result;
  if (!script->Run(context).ToLocal(&result)) return false;
  v8::String::Utf8Value utf8(isolate, result);
  return *utf8 && std::string(*utf8) == expected;
}

bool CheckExceptionRecovery(v8::Isolate* isolate, v8::Local<v8::Context> context,
                            const std::string& realm_name) {
  {
    v8::TryCatch try_catch(isolate);
    auto invalid_source = v8::String::NewFromUtf8Literal(isolate, "let = ;");
    v8::Local<v8::Script> script;
    if (v8::Script::Compile(context, invalid_source).ToLocal(&script) ||
        !try_catch.HasCaught()) {
      std::cerr << "syntax error was not reported\n";
      return false;
    }
  }
  {
    v8::TryCatch try_catch(isolate);
    auto throwing_source = v8::String::NewFromUtf8Literal(
        isolate, "throw new Error('expected runtime exception')");
    v8::Local<v8::Script> script;
    if (!v8::Script::Compile(context, throwing_source).ToLocal(&script)) return false;
    v8::Local<v8::Value> result;
    if (script->Run(context).ToLocal(&result) || !try_catch.HasCaught()) {
      std::cerr << "JavaScript runtime exception was not reported\n";
      return false;
    }
  }
  return RunString(isolate, context, "realmName + ':recovered'",
                   realm_name + ":recovered");
}

bool ExerciseRealm(v8::Isolate* isolate, v8::Local<v8::Context> context,
                   const char* realm_name) {
  v8::Context::Scope context_scope(context);
  auto key = v8::String::NewFromUtf8Literal(isolate, "realmName");
  auto value = v8::String::NewFromUtf8(isolate, realm_name).ToLocalChecked();
  if (!context->Global()->Set(context, key, value).FromMaybe(false) ||
      !InstallNativeFunction(isolate, context)) {
    return false;
  }

  const std::string expected = std::string(realm_name) + ":V8-C++-Rust:42";
  constexpr char kExercise[] =
      "if (addNative(19, 23) !== 42) throw new Error('bad result');"
      "let typeError = false; try { addNative(1, 2, 3); }"
      "catch (error) { typeError = error instanceof TypeError; }"
      "if (!typeError) throw new Error('argument error was not mapped');"
      "let overflowError = false; try { addNative(2147483647, 1); }"
      "catch (error) { overflowError = error.message === 'Rust runtime operation failed'; }"
      "if (!overflowError) throw new Error('Rust failure was not mapped');"
      "realmName + ':V8-C++-Rust:' + addNative(19, 23)";
  if (!RunString(isolate, context, kExercise, expected)) {
    std::cerr << "JavaScript/Rust behavior failed in realm " << realm_name << '\n';
    return false;
  }
  if (!CheckExceptionRecovery(isolate, context, realm_name)) return false;
  isolate->LowMemoryNotification();
  if (!RunString(isolate, context, "realmName + ':after-gc'",
                 std::string(realm_name) + ":after-gc")) {
    std::cerr << "JavaScript did not recover after a GC request in realm "
              << realm_name << '\n';
    return false;
  }
  return true;
}

bool ExerciseOwnership(V8Runtime& host, v8::Isolate* isolate, v8::Local<v8::Context> realm_a,
                       v8::Local<v8::Context> realm_b) {
  auto session_owner = std::make_unique<CounterSession>(host);
  auto& session = *session_owner;
  CounterStats baseline{};
  if (!session.Stats(&baseline)) return false;
  if (host.Close() || host.ReleaseRealm(host.FindRealm(realm_a))) {
    std::cerr << "V8Runtime closed while a session lease is active\n";
    return false;
  }
  if (!session.Install(realm_a) || !session.Install(realm_b)) return false;
  // Local handles made while evaluating must be gone before requesting GC.
  if (!session.Evaluate(realm_a,
      "(() => { const c = createCounter(42); if (c.read() !== 42) throw Error('read');"
      "let rejected = false; try { c.read.call({}); }"
      "catch(e) { rejected = e instanceof TypeError; }"
      "if (!rejected) throw Error('receiver'); return 'ok'; })()", "ok")) return false;
  isolate->LowMemoryNotification();
  CounterStats stats{};
  if (!session.Stats(&stats) || stats.created != baseline.created + 1 ||
      stats.released != baseline.released + 1 || stats.live != baseline.live) {
    std::cerr << "unreachable V8 wrapper did not release its Rust object\n";
    return false;
  }

  bool rejected = false;
  std::thread wrong_owner([&] {
    // Empty handles: a rejected entry must not inspect any V8 state.
    rejected = !session.Evaluate({}, "throw Error('wrong owner')", "") &&
               !session.Install({}) && !session.Close() && !session.Stats(nullptr);
  });
  wrong_owner.join();
  if (!rejected || !session.Evaluate(realm_a,
      "globalThis.retained = createCounter(7); 'ok'", "ok") ||
      !session.Evaluate(realm_b,
      "if (typeof retained !== 'undefined') throw Error('Realm leak');"
      "globalThis.retained = createCounter(9); 'ok'", "ok")) return false;
  {
    v8::Context::Scope scope(realm_a);
    auto name = v8::String::NewFromUtf8Literal(isolate, "retained");
    v8::Local<v8::Value> object;
    if (!realm_a->Global()->Get(realm_a, name).ToLocal(&object) ||
        !realm_b->Global()->Set(realm_b,
            v8::String::NewFromUtf8Literal(isolate, "foreignCounter"), object).FromMaybe(false)) return false;
  }
  if (!session.Evaluate(realm_b,
      "if (foreignCounter.read() !== 7 || retained.read() !== 9) throw Error('cross Realm'); 'ok'",
      "ok")) return false;
  if (!session.Close() || !session.Close() || !session.Stats(&stats) ||
      stats.created != baseline.created + 3 || stats.released != baseline.released + 3 ||
      stats.live != baseline.live ||
      session.Evaluate(realm_a, "'closed'", "closed")) {
    std::cerr << "CounterSession close/stats assertion failed: created=" << stats.created
              << " released=" << stats.released << " live=" << stats.live << '\n';
    return false;
  }
  // Keep the actual JS objects reachable and verify safe invalidation.
  for (auto context : {realm_a, realm_b}) {
    v8::Context::Scope scope(context);
    if (!RunString(isolate, context,
        "(() => { let failures = 0;"
        "try { retained.read(); } catch(e) { if(e.message === 'native session is closed') failures++; }"
        "try { createCounter(1); } catch(e) { if(e.message === 'native session is closed') failures++; }"
        "return String(failures); })()", "2")) return false;
  }
  isolate->LowMemoryNotification();
  if (!session.Stats(&stats) || stats.released != baseline.released + 3 || stats.live != baseline.live) {
    std::cerr << "CounterSession post-GC stats assertion failed\n";
    return false;
  }
  session_owner.reset();
  // Functions and objects may outlive their C++ session. Their JS callback data
  // must remain valid, with its native pointer cleared before session deletion.
  v8::Context::Scope scope(realm_a);
  const bool invalidated = RunString(isolate, realm_a,
      "(() => { try { retained.read(); }"
      "catch(e) { return e.message; } return 'unexpected success'; })()",
      "native session is closed");
  if (!invalidated) std::cerr << "CounterSession wrapper remained callable after destruction\n";
  return invalidated;
}

}
