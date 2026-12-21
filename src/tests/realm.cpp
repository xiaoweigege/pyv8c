#include "runtime/realm.h"
#include <iostream>
#include <stdexcept>

namespace {
// Test-only global. The engine takes its real template from the IDL installer.
pyv8c::Realm::Installation TestContext(v8::Isolate* vm, v8::MicrotaskQueue* queue) {
  auto global = v8::FunctionTemplate::New(vm);
  auto name = v8::String::NewFromUtf8Literal(vm, "Window");
  global->SetClassName(name);
  global->PrototypeTemplate()->Set(v8::Symbol::GetToStringTag(vm), name,
      static_cast<v8::PropertyAttribute>(v8::ReadOnly | v8::DontEnum));
  auto context = v8::Context::New(vm, nullptr, global->InstanceTemplate(), {}, {}, queue);
  if (context.IsEmpty()) return {};
  v8::Context::Scope scope(context);
  if (!context->Global()->DefineOwnProperty(context, v8::String::NewFromUtf8Literal(vm, "window"),
          context->Global(), static_cast<v8::PropertyAttribute>(v8::ReadOnly | v8::DontDelete))
          .FromMaybe(false)) return {};
  return {context};
}
void Expect(pyv8c::Realm& realm, std::string_view source, std::string_view expected) {
  const auto result = realm.Evaluate(source);
  if (result.status != pyv8c::Result::Ok || result.text != expected)
    throw std::runtime_error(std::string(source) + " -> " + result.text);
}
}  // namespace

int main(int argc, char** argv) {
  if (argc != 2) return 2;
  try {
    pyv8c::Platform platform(argv[1]);
    pyv8c::Engine engine(platform.Acquire());
    pyv8c::Agent agent(engine);
    pyv8c::Realm first(agent, TestContext), second(agent, TestContext);
    Expect(first, "1 + 1", "2");
    Expect(first, "window", "[object Window]");
    Expect(second, "window === globalThis && this === window", "true");
    Expect(first, "window.count = 1; Promise.resolve().then(() => count++); count", "1");
    Expect(second, "typeof count", "undefined");
    Expect(first, "count", "2");
    if (first.Evaluate("throw new TypeError('failed')").status != pyv8c::Result::Exception)
      throw std::runtime_error("Expected exception");
    Expect(first, "count", "2");
    return 0;
  } catch (const std::exception& error) {
    std::cerr << error.what() << '\n';
    return 1;
  }
}
