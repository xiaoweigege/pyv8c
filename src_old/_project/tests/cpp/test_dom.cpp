#include "support/web_session.h"
#include "probe_abi.h"
#include <iostream>
#include "support/counter_session.h"
#include "test_support.h"
namespace pyv8c::tests {
bool ExerciseDom(V8Runtime& host, v8::Isolate* isolate, v8::Local<v8::Context> context) {
  WebSession session(host);
  if (!session.Install(context) || !WebSessionTestAccess::NestedResult(session, context)) return false;
  constexpr char script[] =
      "if (Object.getPrototypeOf(nested)!==Object.prototype || !Object.hasOwn(nested,'__proto__') ||"
      " !Array.isArray(nested.__proto__) || nested.__proto__[0]!==document || nested.__proto__[1]!==document ||"
      " nested.__proto__[2]!==null) throw Error('nested result'); delete globalThis.nested;"
      "if (window!==globalThis || window!==self || window!==this || window.window!==window"
      " || !(window instanceof Window) || !(window instanceof EventTarget)"
      " || window.document!==document || document.defaultView!==window"
      " || Object.getPrototypeOf(window)!==Window.prototype || Object.getPrototypeOf(Window)!==EventTarget"
      " || Object.prototype.toString.call(window)!=='[object Window]'"
      " || document.implementation.createHTMLDocument().defaultView!==null) throw Error('Window identity '+JSON.stringify([window===globalThis,window===self,window===this,window.window===window,window instanceof Window,window instanceof EventTarget,window.document===document,document.defaultView===window,Object.getPrototypeOf(window)===Window.prototype,Object.getPrototypeOf(Window)===EventTarget,Object.prototype.toString.call(window),document.implementation.createHTMLDocument().defaultView]));"
      "const named=Object.getPrototypeOf(Window.prototype);"
      "if (Object.getPrototypeOf(named)!==EventTarget.prototype || Object.hasOwn(named,'constructor')"
      " || Reflect.setPrototypeOf(window,{})) throw Error('WindowProperties');"
      "if (typeof Navigator.prototype.getBattery!=='function' || typeof Document.parseHTMLUnsafe!=='function'"
      " || typeof window.fetch!=='function' || typeof EventTarget.prototype.addEventListener!=='function')"
      " throw Error('missing generated members');"
      "for (const call of [()=>document.designMode,()=>{document.designMode='x'},()=>document.querySelectorAll('x')]) {"
      " let error; try {call()} catch(e){error=e.name} if(error!=='NotSupportedError') throw Error('stub'); }"
      "globalThis.rejection=''; window.fetch('/').catch(e=>globalThis.rejection=e.name);"
      "const first = document.createElement('div');"
      "if (first !== first || first.nodeType !== 1 || first.tagName !== 'DIV') throw Error('identity');"
      "const comment = new Comment('native'); const createdComment = document.createComment('factory');"
      "if (comment.data !== 'native' || createdComment.data !== 'factory') throw Error('comment route');"
      "if (Object.getPrototypeOf(Element)!==Node || !(first instanceof EventTarget) || Object.getPrototypeOf(Element.prototype)!==Node.prototype"
      " || Object.getPrototypeOf(Node.prototype)!==EventTarget.prototype || first.constructor!==HTMLDivElement"
      " || Node.ELEMENT_NODE!==1 || first.ELEMENT_NODE!==1 || MutationObserver.length!==1"
      " || MutationObserver.prototype.observe.length!==1) throw Error('IDL template');"
      "const attr=Object.getOwnPropertyDescriptor(Element.prototype,'id');"
      "if (!attr.enumerable || !attr.configurable || attr.set.length!==1 || attr.get.name!=='get id'"
      " || first.getAttribute.name!=='getAttribute' || 'prototype' in first.getAttribute) throw Error('descriptor');"
      "for (const [call,expected] of [[()=>first.cloneNode(),'NotSupportedError'],"
      " [()=>Element.prototype.getAttribute.call(document,'id'),'TypeError']]) {"
      " let error; try {call()} catch(e){error=e.name} if(error!==expected) throw Error(expected); }"
      "first.id = 'sample'; first.className = 'card';"
      "if (first.id !== 'sample' || first.className !== 'card') throw Error('attribute getters');"
      "first.title = 'tooltip'; first.lang = 'zh-CN'; first.appendChild(document.createTextNode('plain text'));"
      "if (first.title !== 'tooltip' || first.lang !== 'zh-CN' || first.textContent !== 'plain text'"
      " || document.currentScript !== null || document.documentURI !== document.URL"
      " || !['loading','interactive','complete'].includes(document.readyState)) throw Error('generic property route');"
      "if (first.getAttribute('id') !== 'sample' || !first.hasAttribute('class')) throw Error('attributes');"
      "document.body.appendChild(first);"
      "if (document.body.firstChild !== first || first.parentNode !== document.body || !first.isConnected) throw Error('tree');"
      "if (document.querySelector('#sample') !== first || document.getElementById('sample') !== first) throw Error('query');"
      "const second = document.createElement('div'); document.body.appendChild(second);"
      "if (first.nextSibling !== second || second.previousSibling !== first) throw Error('siblings');"
      "document.body.removeChild(first); if (first.parentNode !== null || first.isConnected) throw Error('remove');"
      "let observerRecords = 0; const observer = new MutationObserver((records, owner) => {"
      " if (owner !== observer) throw Error('observer owner'); observerRecords += records.length; });"
      "observer.observe(document.body, {childList:true, attributes:true});"
      "second.setAttribute('data-state', 'ready'); document.body.appendChild(first);"
      "'dom-ok'";
  if (!WebSessionTestAccess::Evaluate(session, context, script, "dom-ok") ||
      !WebSessionTestAccess::Evaluate(session, context, "rejection", "TypeError") ||
      !WebSessionTestAccess::Evaluate(session, context, "String(observerRecords)", "1")) {
    std::cerr << "DOM script failed\n";
    return false;
  }
  const auto stats = session.Stats();
  if (stats.size() != 3 || stats[2] == 0) {
    std::cerr << "DOM stats failed\n";
    return false;
  }
  if (!session.Close() || !session.Close()) return false;
  const auto closed_stats = session.Stats();
  return closed_stats.size() == 3 && closed_stats[2] == 0;
}

bool ExerciseSharedHost(V8Runtime& host, v8::Isolate* isolate) {
  const auto first_page = MakeTestPage(host), second_page = MakeTestPage(host);
  auto first_context = host.GetRealm(first_page.realm);
  auto second_context = host.GetRealm(second_page.realm);
  if (first_context.IsEmpty() || second_context.IsEmpty()) return false;
  WebSession first(host), second(host);
  CounterSession first_native(host), second_native(host);
  if (!first.Install(first_context) || !second.Install(second_context) ||
      !first_native.Install(first_context) || !second_native.Install(second_context)) return false;

  constexpr char setup[] =
      "globalThis.counter = createCounter(7);"
      "globalThis.saved = document.body;"
      "globalThis.deliveries = 0;"
      "globalThis.watcher = new MutationObserver(() => deliveries++);"
      "watcher.observe(document.body, {attributes:true});"
      "document.body.id = 'ready'; 'ok'";
  if (!WebSessionTestAccess::Evaluate(first, first_context, setup, "ok") ||
      !WebSessionTestAccess::Evaluate(second, second_context, setup, "ok") ||
      !WebSessionTestAccess::Evaluate(first, first_context, "String(deliveries)", "1") ||
      !WebSessionTestAccess::Evaluate(second, second_context, "String(deliveries)", "1")) return false;

  bool rejected = false;
  std::thread foreign([&] {
    rejected = !host.Close() && host.AttachSession() == nullptr &&
               host.CreateRealm({}) == 0 && host.GetRealm(1).IsEmpty() &&
               host.AllocateObserverId() == 0 && !host.Run([](auto&) { return true; });
  });
  foreign.join();
  if (!rejected || host.Close() || !first.Close() || !first_native.Close()) return false;

  // Closing one feature session must not close the shared Runtime or leave
  // its wrapper pins alive. The surviving Realm still receives its observer.
  auto stats = second.Stats();
  if (stats.size() != 3 || stats[2] != 4 ||
      !WebSessionTestAccess::Evaluate(second, second_context,
          "document.body.id = 'still-open'; String(counter.read())", "7") ||
      !WebSessionTestAccess::Evaluate(second, second_context, "String(deliveries)", "2")) return false;

  // Functions and nodes retained by the closed Context are safely invalidated.
  if (!WebSessionTestAccess::Evaluate(second, first_context,
      "(() => { try { saved.getAttribute('id'); } catch(e) { return e.name; } })()",
      "InvalidStateError")) return false;
  const auto extra = MakeTestPage(host);
  WebSession independent(host);
  if (!independent.Install(host.GetRealm(extra.realm))) return false;
  if (!WebSessionTestAccess::Evaluate(second, second_context,
      "globalThis.child = document.body.appendChild(document.createElement('iframe'));"
      "globalThis.beforeClose = child.contentWindow; String(length)", "1")) return false;
  if (!independent.Close() || host.CloseObject(extra.browser)) return false;
  if (!WebSessionTestAccess::Evaluate(second, second_context,
      "const survived = length === 1 && child.contentWindow === beforeClose && !beforeClose.closed;"
      "child.remove(); globalThis.child = null; String(survived)", "true")) return false;
  auto proxy = second_context->Global();
  DocumentToken next{};
  std::uint64_t replacement = 0;
  if (proxy == first_context->Global() ||
      host.ReplaceWindow(second_page.realm, &next, &replacement)) return false;
  auto fresh = host.GetRealm(replacement);
  if (fresh.IsEmpty() || fresh == second_context || fresh->Global() != proxy ||
      !host.GetRealm(second_page.realm).IsEmpty() || !second.Install(fresh) ||
      !WebSessionTestAccess::Evaluate(second, fresh, "window === top && parent === frames && frames === window && "
          "document.defaultView === window && typeof saved === 'undefined'", "true")) return false;
  if (!second.Close() || !second_native.Close()) return false;
  stats = second.Stats();
  CounterStats counters{};
  return stats.size() == 3 && stats[2] == 0 &&
         second_native.Stats(&counters) && counters.live == 0 &&
         counters.created == counters.released && host.CloseObject(first_page.browser) == 0 &&
         host.CloseObject(second_page.browser) == 0;
}

}
