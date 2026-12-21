#include "bridge/bindings.h"
#include <iostream>
#include <fstream>
#include <vector>
#include <stdexcept>
#include "effects.h"

namespace {
void Check(pyv8c::Realm& realm, std::string_view source, std::string_view expected="true") {
  const auto result = realm.Evaluate(source);
  if (result.status != pyv8c::Result::Ok || result.text != expected)
    throw std::runtime_error(std::string(source) + " -> " + result.text);
}

// Use V8's real-property query to prove an existence probe does not force the
// deferred constructor. Reuse the same templates across two independent Realms.
void TestProbes(pyv8c::Engine& engine, pyv8c::Agent& agent, const std::vector<uint8_t>& bytes) {
  pyv8c::Bindings deep(engine, bytes);
  constexpr auto config =
      R"({"op":"configure","mode":"deep","enabled":true,"buffer_size":128,"max_string_length":80})";
  if (!deep.Trace(config, [](void*, const char*, size_t) {}, nullptr))
    throw std::runtime_error("deep trace configuration failed");
  pyv8c::Realm a(agent, deep.installer()), b(agent, deep.installer());
  auto* vm = engine.isolate();
  v8::Isolate::Scope entered(vm);
  v8::HandleScope handles(vm);
  auto key = v8::String::NewFromUtf8Literal(vm, "DOMMatrix");
  auto lazy = [&](pyv8c::Realm& realm) {
    auto ctx = realm.context();
    v8::Context::Scope scope(ctx);
    return ctx->Global()->HasRealNamedCallbackProperty(ctx, key).FromJust();
  };
  Check(a, "'DOMMatrix' in window");
  if (!lazy(a)) throw std::runtime_error("deep query eagerly resolved DOMMatrix");
  Check(a, "typeof DOMMatrix === 'function'");
  if (lazy(a) || !lazy(b)) throw std::runtime_error("lazy installation crossed Realms");
  auto name = v8::String::NewFromUtf8Literal(vm, "shared");
  Check(a, "globalThis.shared = new DOMRect(3); true");
  {
    v8::Context::Scope first(a.context());
    auto rect = a.context()->Global()->Get(a.context(), name).ToLocalChecked();
    v8::Context::Scope second(b.context());
    b.context()->Global()->Set(b.context(), name, rect).Check();
  }
  Check(b, "shared.extra = 9; 'x' in shared && shared.x === 3 && !(shared instanceof DOMRect)");
  Check(a, "Object.getOwnPropertyDescriptor(shared, 'extra').value === 9");
  TestGc(a, vm);
}
}
int main(int argc, char** argv) {
  if (argc != 3) return 2;
  try {
    pyv8c::Platform platform(argv[1]);
    pyv8c::Engine engine(platform.Acquire());
    pyv8c::Agent agent(engine);
    std::ifstream input(argv[2],std::ios::binary);
    std::vector<uint8_t> bytes(std::istreambuf_iterator<char>{input},{});
    pyv8c::Bindings bindings(engine,bytes);
    pyv8c::Realm a(agent,bindings.installer()), b(agent,bindings.installer());
    Check(a,"1+1","2");
    Check(a,R"JS((() => {
      const base = HTMLElement;
      globalThis.HTMLElement = null;
      const ctor = Object.getOwnPropertyDescriptor(globalThis, 'HTMLDivElement').value;
      ctor.prototype.marker = 1;
      return ctor === HTMLDivElement && Object.getPrototypeOf(ctor) === base &&
        Object.getPrototypeOf(ctor.prototype) === base.prototype;
    })())JS");
    Check(b,"typeof HTMLElement === 'function' && HTMLDivElement.prototype.marker === undefined");
    Check(a,"window","[object Window]");
    Check(a,"window === globalThis && self === frames && window instanceof Window");
    Check(a,"Object.getPrototypeOf(DOMRect) === DOMRectReadOnly && !Object.getOwnPropertyDescriptor(DOMPoint,'prototype').writable");
    Check(a,R"JS(
      const seen = [];
      const rect = DOMRect.fromRect(new Proxy({x: 4, width: -3},{get(t,k){seen.push(k);return t[k]}}));
      seen.join() === 'height,width,x,y' && rect instanceof DOMRect && rect instanceof DOMRectReadOnly && rect.left === 1
    )JS");
    Check(a,"rect.x = 6; rect.toJSON().left === 3 && rect.right === 6");
    Check(a,"const p = DOMPoint.fromPoint({y:5});p.z=Infinity; p.z===Infinity && p.y===5 && p.w===1 && new DOMPoint().w===1");
    Check(a,R"JS((()=>{try {Object.getOwnPropertyDescriptor(DOMPointReadOnly.prototype,'x').get.call(rect)}catch(e){return e instanceof TypeError}})())JS");
    Check(a,R"JS((()=>{try {DOMPoint.fromPoint({get w(){throw 42}})}catch(e){return e===42}})())JS");
    {
      auto* vm=engine.isolate();
      v8::Isolate::Scope entered(vm);
      v8::HandleScope handles(vm);
      v8::Context::Scope scope(a.context());
      auto key=v8::String::NewFromUtf8Literal(vm,"borrowed");
      Check(a,"globalThis.borrowed=rect; true");
      auto rect=a.context()->Global()->Get(a.context(),key).ToLocalChecked();
      v8::Context::Scope second(b.context());
      b.context()->Global()->Set(b.context(),key,rect).Check();
    }
    Check(b,"!(borrowed instanceof DOMRect) && Object.getOwnPropertyDescriptor(DOMRectReadOnly.prototype,'left').get.call(borrowed)===3");
    Check(b,"borrowed.x=12; true");
    Check(a,"rect.left===9");
    Check(a,"(() => {try{p.matrixTransform()}catch(e){return e.message.includes('not implemented')}})()");
    if(bindings.Diagnostics(true) != R"({"DOMPointReadOnly.matrixTransform.method":1})" || bindings.Diagnostics(false)!="{}")
      throw std::runtime_error("unexpected placeholder diagnostics");
    TestEffects(a);
    TestDetachedPromise(agent,bindings,b);
    TestGc(a,engine.isolate());
    TestProbes(engine, agent, bytes);
    return 0;
  } catch(const std::exception& error) {
    std::cerr << error.what() << '\n'; return 1;
  }
}
