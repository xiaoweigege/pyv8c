#pragma once
#include "bridge/bindings.h"
#include <stdexcept>

inline void TestEffects(pyv8c::Bindings& bindings, pyv8c::Realm& realm) {
  auto expect = [&](std::string_view script, std::string_view expected) {
    const auto result = realm.Evaluate(script);
    if (result.status != pyv8c::Result::Ok || result.text != expected)
      throw std::runtime_error("effect: " + result.text + " (expected " + std::string(expected) + ")");
  };
  expect(R"JS((() => {
    const log = globalThis.eventLog = [], target = new EventTarget(), event = new Event('a', {cancelable:true});
    function late() { log.push('late'); }
    target.addEventListener('a', function (current) {
      if (current !== event || event.currentTarget !== this || event.target !== target ||
          event.eventPhase !== 2 || event.composedPath()[0] !== target) throw Error('identity');
      log.push('first');
      target.removeEventListener('a', late);
      target.addEventListener('a', late);
      current.preventDefault();
      try { this.dispatchEvent(current); } catch (error) { log.push(error.name); }
      this.dispatchEvent(new Event('a'));
      queueMicrotask(() => log.push('queued'));
    }, {once:true});
    target.addEventListener('a', late);
    Promise.resolve().then(() => log.push('promise'));
    log.push(target.dispatchEvent(event), event.currentTarget === null);
    return log.join();
  })())JS", "first,InvalidStateError,late,false,true");
  expect("eventLog.join()", "first,InvalidStateError,late,false,true,promise,queued");
  expect(R"JS((() => {
    const target = new EventTarget(), log = [];
    const listener = { handleEvent(e) { log.push(e.type); e.preventDefault(); } };
    target.addEventListener('x', listener, {passive:true});
    target.addEventListener('x', listener);
    target.addEventListener('x', e => e.stopImmediatePropagation());
    target.addEventListener('x', () => log.push('stopped'));
    target.addEventListener('y', listener);
    log.push(target.dispatchEvent(new Event('x', {cancelable:true})));
    target.removeEventListener('x', listener);
    target.dispatchEvent(new Event('y'));
    return log.join();
  })())JS", "x,true,y");
  expect(R"JS((() => {
    const p = new URLSearchParams('?a=1&b=2');
    const entries = p.entries(), keys = p.keys(), before = entries.next().value.join('=');
    p.delete('a');
    p.append('c','+');
    return [before, entries.next().value.join('='), keys.next().value,
            p.size, String(p), p[Symbol.iterator] === p.entries].join('|');
  })())JS", "a=1|c=+|b|2|b=2&c=%2B|true");
  expect(R"JS((() => {
    globalThis.promiseResult = 'waiting';
    new Blob(['hello','!']).text().then(s => globalThis.promiseResult = s);
    return promiseResult;
  })())JS", "waiting");
  expect("promiseResult", "waiting");
  if (bindings.TaskWait(realm) != 0 || bindings.RunTask(realm).status != pyv8c::Result::Ok ||
      bindings.TaskWait(realm) != UINT64_MAX)
    throw std::runtime_error("read must consume exactly one owner task");
  expect("promiseResult", "hello!");
  expect(R"JS((() => {
    const target = new EventTarget(), log = [];
    target.addEventListener('x', () => { throw new Error('expected listener failure') });
    target.addEventListener('x', e => log.push(e.type));
    return target.dispatchEvent(new Event('x')) && log.join();
  })())JS", "x");
}

inline void TestDetachedPromise(pyv8c::Agent& agent, pyv8c::Bindings& bindings, pyv8c::Realm& survivor) {
  auto* vm = agent.isolate();
  v8::Isolate::Scope entered(vm);
  {
    // Nest the two evaluations so neither runs a checkpoint until after the
    // temporary Realm closes. The observer belongs to the surviving Realm.
    v8::HandleScope handles(vm);
    auto active = survivor.context();
    v8::Context::Scope outer(active);
    pyv8c::Realm retiring(agent, bindings.installer());
    auto key = v8::String::NewFromUtf8Literal(vm, "pendingText");
    v8::Local<v8::Value> task;
    {
      auto old = retiring.context();
      v8::Context::Scope inner(old);
      if (retiring.Execute("globalThis.pendingText = new Blob(['retired']).text()").status != pyv8c::Result::Ok ||
          !old->Global()->Get(old, key).ToLocal(&task) || !task->IsPromise())
        throw std::runtime_error("unable to create a pending operation");
    }
    if (!active->Global()->Set(active, key, task).FromMaybe(false) ||
        survivor.Execute(R"JS(
          globalThis.delivered = [];
          pendingText.then(x => delivered.push(x));
          new Blob(['active']).text().then(x => delivered.push(x));
        )JS").status != pyv8c::Result::Ok)
      throw std::runtime_error("unable to register cross-Realm observers");
  }
  agent.queue()->PerformCheckpoint(vm);
  if (bindings.TaskWait(survivor) != 0 || bindings.RunTask(survivor).status != pyv8c::Result::Ok ||
      bindings.TaskWait(survivor) != UINT64_MAX)
    throw std::runtime_error("unexpected surviving tasks");
  const auto result = survivor.Evaluate("delete globalThis.pendingText; delivered.join()");
  if (result.status != pyv8c::Result::Ok || result.text != "active")
    throw std::runtime_error("late promise delivery after detach: " + result.text);
}

inline void TestTimers(pyv8c::Agent& agent, pyv8c::Bindings& bindings, pyv8c::Realm& survivor) {
  auto* vm = agent.isolate();
  v8::Isolate::Scope entered(vm);
  v8::Global<v8::Object> argument;
  v8::Global<v8::Context> retained;
  {
    pyv8c::Realm old(agent, bindings.installer());
    v8::HandleScope handles(vm);
    auto ctx = old.context();
    retained.Reset(vm, ctx);
    v8::Context::Scope scope(ctx);
    auto code = v8::String::NewFromUtf8Literal(vm, R"JS((() => {
      const token = {};
      setInterval(() => {}, 60000, token);
      return token;
    })())JS");
    v8::Local<v8::Script> script;
    v8::Local<v8::Value> obj;
    if (!v8::Script::Compile(ctx, code).ToLocal(&script) || !script->Run(ctx).ToLocal(&obj) ||
        !obj->IsObject() || bindings.TaskWait(old) == UINT64_MAX ||
        bindings.TaskWait(survivor) != UINT64_MAX)
      throw std::runtime_error("timer ownership crossed Realms");
    argument.Reset(vm, obj.As<v8::Object>());
    argument.SetWeak();
  }
  vm->LowMemoryNotification();
  if (!argument.IsEmpty()) throw std::runtime_error("retired timer retained its arguments");
}

inline void TestGc(pyv8c::Realm& realm, pyv8c::Bindings& bindings, v8::Isolate* vm) {
  v8::Isolate::Scope entered(vm);
  v8::Global<v8::Object> weak, dependent, detached;
  {
    v8::HandleScope handles(vm);
    auto ctx = realm.context();
    v8::Context::Scope scope(ctx);
    // This closure points back to its own target. A bridge-side strong root
    // for the callback would retain the entire cycle indefinitely.
    auto code = v8::String::NewFromUtf8Literal(vm, R"JS((() => {
      const target = new EventTarget();
      target.addEventListener('cycle', () => target);
      return target;
    })())JS");
    v8::Local<v8::Script> script;
    v8::Local<v8::Value> target;
    if (!v8::Script::Compile(ctx, code).ToLocal(&script) || !script->Run(ctx).ToLocal(&target) ||
        !target->IsObject()) throw std::runtime_error("unable to create listener cycle");
    weak.Reset(vm, target.As<v8::Object>());
    weak.SetWeak();
    // Composite signals have no strong native roots. A live subscription
    // must keep its wrapper reachable only until cancellation or removal.
    auto signals = v8::String::NewFromUtf8Literal(vm, R"JS((() => {
      globalThis.sourceController = new AbortController();
      globalThis.compositeReason = null;
      const a = AbortSignal.any([sourceController.signal]);
      const b = AbortSignal.any([sourceController.signal]);
      a.addEventListener('abort', e => { compositeReason = e.target.reason; });
      b.onabort = () => { throw Error('detached observer'); };
      b.onabort = null;
      return [a, b];
    })())JS");
    v8::Local<v8::Value> pair, a, b;
    if (!v8::Script::Compile(ctx, signals).ToLocal(&script) || !script->Run(ctx).ToLocal(&pair) ||
        !pair->IsArray() || !pair.As<v8::Array>()->Get(ctx, 0).ToLocal(&a) ||
        !pair.As<v8::Array>()->Get(ctx, 1).ToLocal(&b) || !a->IsObject() || !b->IsObject())
      throw std::runtime_error("unable to create signal lifetime probes");
    dependent.Reset(vm, a.As<v8::Object>());
    detached.Reset(vm, b.As<v8::Object>());
    dependent.SetWeak();
    detached.SetWeak();
    auto stop = [](const v8::FunctionCallbackInfo<v8::Value>& info) { info.GetIsolate()->TerminateExecution(); };
    v8::Local<v8::Function> interrupt;
    if (!v8::Function::New(ctx, stop).ToLocal(&interrupt) ||
        !ctx->Global()->Set(ctx, v8::String::NewFromUtf8Literal(vm, "terminateListener"), interrupt).FromMaybe(false))
      throw std::runtime_error("unable to install termination probe");
  }
  vm->LowMemoryNotification();
  if (!weak.IsEmpty()) throw std::runtime_error("listener cycle has a native strong root");
  if (dependent.IsEmpty() || !detached.IsEmpty()) throw std::runtime_error("invalid signal lifetime");
  auto cancelled = realm.Evaluate("sourceController.abort(42); compositeReason");
  if (cancelled.status != pyv8c::Result::Ok || cancelled.text != "42")
    throw std::runtime_error("missing dependent notification after collection");
  vm->LowMemoryNotification();
  if (!dependent.IsEmpty()) throw std::runtime_error("source retained settled dependent signal");
  auto result = realm.Evaluate(R"JS(
    const interruptedTarget = new EventTarget(), interruptedEvent = new Event('stop');
    let followingCalls = 0;
    interruptedTarget.addEventListener('stop', () => {
      terminateListener();
      // Termination is observed at the next interrupt check, not necessarily
      // at the native return boundary. Bound the loop even on a broken build.
      for (let i = 0; i < 100000; ++i) {}
    }, {once:true});
    interruptedTarget.addEventListener('stop', () => ++followingCalls);
    interruptedTarget.dispatchEvent(interruptedEvent);
  )JS");
  if (result.status != pyv8c::Result::Terminated) throw std::runtime_error("listener termination was swallowed");
  vm->CancelTerminateExecution();
  auto armed = realm.Evaluate(R"JS(
    setInterval(() => {
      terminateListener();
      for (let i = 0; i < 100000; ++i) {}
    }, 0)
  )JS");
  if (armed.status != pyv8c::Result::Ok || bindings.RunTask(realm).status != pyv8c::Result::Terminated)
    throw std::runtime_error("interval termination was swallowed");
  vm->CancelTerminateExecution();
  if (bindings.TaskWait(realm) != UINT64_MAX)
    throw std::runtime_error("terminated interval was rearmed");
  auto recovered = realm.Evaluate(R"JS(
    followingCalls === 0 && interruptedEvent.currentTarget === null &&
    interruptedTarget.dispatchEvent(interruptedEvent) && followingCalls === 1
  )JS");
  if (recovered.status != pyv8c::Result::Ok || recovered.text != "true")
    throw std::runtime_error("dispatch state leaked after termination: " + recovered.text);
}
