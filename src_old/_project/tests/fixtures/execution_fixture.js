globalThis.executionEvidence = {order: [], rejection: [], identity: false};
const evidence = executionEvidence;
const item = document.createElement('div');
item.id = 'fixture';
{
  const script = document.createElement('script');
  script.noModule = true;
  item.title = '中文';
  item.setAttribute('lang', 'zh');
  evidence.reflection = [item.getAttribute('title'), item.lang, script.getAttribute('nomodule')];
  script.noModule = false;
  item.removeAttribute('title');
  evidence.reflection.push(script.hasAttribute('nomodule'), item.title);
}
{
  const target = document.createElement('div');
  const values = [];
  values.push(target.toggleAttribute('data-x'), target.hasAttribute('data-x'));
  values.push(target.toggleAttribute('data-x', true), target.hasAttribute('data-x'));
  values.push(target.toggleAttribute('data-x', undefined), target.hasAttribute('data-x'));
  values.push(target.toggleAttribute('data-x', false), target.hasAttribute('data-x'));
  target.removeAttribute('data-x');
  values.push(target.hasAttribute('data-x'));
  evidence.attributeMethods = values;
}
document.body.appendChild(item);
evidence.identity = document.getElementById('fixture') === item;
{
  const root = document.documentElement;
  const before = root.getAttribute('dir');
  document.dir = 'RTL';
  const results = evidence.webApi = [document.dir, root.getAttribute('dir'),
    document.contains(item), item.contains(item), item.contains(null), item.contains(undefined),
    item.hasChildNodes(), document.hasChildNodes(), document.getElementById('missing') === null];
  root.setAttribute('dir', 'unknown');
  results.push(document.dir);
  if (before === null) root.removeAttribute('dir'); else root.setAttribute('dir', before);
  for (const fn of [() => item.contains(), () => item.contains({}), () => Node.prototype.contains.call({}, item)]) {
    try { fn(); results.push('accepted'); } catch (e) { results.push(e.name); }
  }
}
const watcher = new MutationObserver(() => evidence.order.push('mutation'));
watcher.observe(item, {attributes: true});
// An unrelated mutation must not reserve a notification ahead of the Promise.
document.createElement('div').id = 'unobserved';
Promise.resolve().then(() => {
  evidence.order.push('promise');
  Promise.resolve().then(() => evidence.order.push('nested'));
});
item.id = 'changed';
queueMicrotask(() => evidence.order.push('queued'));
evidence.order.push('script');
{
  const log = evidence.observers = [];
  const frame = document.createElement('iframe');
  document.body.appendChild(frame);
  const child = frame.contentDocument.body;
  const detached = new frame.contentWindow.MutationObserver(() => log.push('retired'));
  detached.observe(child, {attributes:true});
  child.id = 'before-removal';
  frame.remove();
  const target = document.createElement('div');
  const first = new MutationObserver((records, self) => {
    log.push(records.length, self === first);
    second.disconnect();
    self.disconnect();
  });
  const second = new MutationObserver(() => log.push('disconnected'));
  first.observe(target, {attributes:true});
  target.id = 'discard';
  first.disconnect();
  first.observe(target, {attributes:true});
  second.observe(target, {attributes:true});
  target.id = 'deliver';
}
{
  const log = evidence.reentry = [];
  const target = document.createElement('div');
  function again() {
    log.push('once');
    if (log.length === 1) {
      target.addEventListener('again', again, {once:true});
      target.dispatchEvent(new Event('again'));
    }
  }
  target.addEventListener('again', again, {once:true});
  target.dispatchEvent(new Event('again'));
  target.dispatchEvent(new Event('again'));
  const observer = new MutationObserver((records, self) => {
    self.disconnect();
    log.push(target.id);
    if (target.id === 'first') {
      Promise.resolve().then(() => log.push('promise'));
      self.observe(target, {attributes:true});
      target.id = 'second';
      queueMicrotask(() => log.push('queued'));
    }
  });
  observer.observe(target, {attributes:true});
  target.id = 'first';
}
const trace = evidence.dispatch = [];
const bus = new EventTarget();
const outer = new Event('outer', {bubbles:true, cancelable:true});
document.addEventListener('outer', e => trace.push('capture:' + e.eventPhase), true);
document.addEventListener('outer', e => trace.push('bubble:' + e.eventPhase));
bus.addEventListener('inner', function(e) {
  trace.push('inner', this === bus && e.target === bus && e.currentTarget === bus);
  Promise.resolve().then(() => trace.push('inner.promise'));
  bus.dispatchEvent(new Event('inner'));
}, {once:true});
item.addEventListener('outer', function(e) {
  trace.push('outer', e === outer && e.target === item && this === item && !e.isTrusted);
  queueMicrotask(() => {
    trace.push('queued');
    Promise.resolve().then(() => trace.push('nested.promise'));
  });
  try { item.dispatchEvent(e); } catch (error) { trace.push(error.name); }
  trace.push(bus.dispatchEvent(new Event('inner')), e.currentTarget === item);
  e.preventDefault();
});
Promise.resolve().then(() => trace.push('before.promise'));
trace.push(item.dispatchEvent(outer), outer.defaultPrevented, outer.currentTarget === null, outer.eventPhase);
queueMicrotask(() => trace.push('after'));
trace.push('returned');
const rejectionTrace = evidence.rejectionTrace = [];
const recordRejection = function(event) {
  rejectionTrace.push([event.type, event instanceof Event, event instanceof PromiseRejectionEvent,
    event.promise === globalThis.rejected, event.reason, event.target === window,
    event.currentTarget === window, this === window, event.eventPhase, event.isTrusted,
    event.bubbles, event.cancelable, event.composed, event.defaultPrevented]);
};
addEventListener('unhandledrejection', recordRejection, {once:true});
addEventListener('rejectionhandled', recordRejection, {once:true});
const samplePromise = Promise.resolve(1);
const sampleReason = {};
const sample = new PromiseRejectionEvent('sample', {promise:samplePromise, reason:sampleReason, cancelable:true});
const missing = init => {
  try { new PromiseRejectionEvent('sample', init); return 'accepted'; } catch (e) { return e.name; }
};
evidence.rejectionConstructor = [sample.promise === samplePromise, sample.reason === sampleReason,
  sample.cancelable, sample.isTrusted, sample.bubbles, sample.composed,
  Reflect.ownKeys(PromiseRejectionEvent.prototype).map(String), Reflect.ownKeys(sample).map(String),
  Object.getOwnPropertyDescriptor(sample, 'isTrusted').enumerable,
  Object.getOwnPropertyDescriptor(sample, 'isTrusted').configurable,
  Object.getOwnPropertyDescriptor(PromiseRejectionEvent.prototype, 'promise').enumerable,
  Object.getOwnPropertyDescriptor(PromiseRejectionEvent.prototype, 'promise').configurable,
  missing({}), missing({promise:undefined}),
  new PromiseRejectionEvent('sample', {promise:1}).promise instanceof Promise];
globalThis.onunhandledrejection = event => {
  evidence.rejection.push('unhandled:' + event.reason);
  // Chrome's default console reporting is not part of the result comparison.
  event.preventDefault();
  rejectionTrace.push(['property', event.defaultPrevented, event.isTrusted]);
};
addEventListener('unhandledrejection', e => rejectionTrace.push(['after', e.defaultPrevented, e.isTrusted]), {once:true});
globalThis.onrejectionhandled = event => {
  event.preventDefault();
  rejectionTrace.push(['handled property', event.defaultPrevented, event.isTrusted]);
  evidence.rejection.push('handled:' + event.reason);
  globalThis.executionReady = true;
};
globalThis.rejected = Promise.reject('expected');
evidence.receivers = (() => {
  const frame = document.body.appendChild(document.createElement('iframe'));
  const child = frame.contentWindow;
  const desc = Object.getOwnPropertyDescriptor;
  const check = f => { try { return f(); } catch (e) { return e.name; } };
  function borrow(a,b) {
    const target = new b.EventTarget();
    const event = new b.Event('sample', {cancelable:true});
    const observer = new b.MutationObserver(()=>{});
    const add = a.EventTarget.prototype.addEventListener;
    const get = (obj,key,x) => desc(obj,key).get.call(x);
    const timer = a.setTimeout;
    const log = [];
    return [
      ...['navigator','screen','performance','history','document'].map(k =>
        check(()=> get(a,k,b) === b[k] && b[k] !== a[k])),
      check(()=> get(a.Navigator.prototype,'languages',b.navigator) === b.navigator.languages),
      check(()=> get(a.Screen.prototype,'width',b.screen) === b.screen.width),
      check(()=> get(a.Performance.prototype,'timeOrigin',b.performance) === b.performance.timeOrigin),
      check(()=> a.Performance.prototype.now.call(b.performance) >= 0),
      check(()=> get(a.Event.prototype,'type',event) === 'sample'),
      check(()=> { add.call(target,'sample',e=>log.push(e)); return a.EventTarget.prototype.dispatchEvent.call(target,event) && log[0] === event; }),
      check(()=> { a.Event.prototype.preventDefault.call(event); return event.defaultPrevented; }),
      check(()=> { a.MutationObserver.prototype.disconnect.call(observer); return true; }),
      check(()=> { const id=timer.call(b,()=>{},60000); a.clearTimeout.call(b,id); return id>0; }),
      check(()=> a.Document.prototype.createElement.call(b.document,'div').ownerDocument===b.document),
      check(()=> get(a,'navigator',{})),
      check(()=> a.Performance.prototype.now.call(Object.create(b.Performance.prototype))),
      check(()=> add.call({},'sample',()=>{})),
      check(()=> get(a.Navigator.prototype,'languages',new Proxy(b.navigator,{}))),
      check(()=> a.EventTarget.prototype.dispatchEvent.call(new Proxy(target,{}),event))
    ];
  }
  const result = [borrow(window, child),borrow(child,window)];
  result.push(check(() => {
    desc(window,'clientInformation').set.call(child,42);
    return child.clientInformation === 42 && window.clientInformation === window.navigator;
  }));
  frame.remove();
  return result;
})();
evidence.nodes = (() => {
  const frame = document.body.appendChild(document.createElement('iframe'));
  const w = frame.contentWindow;
  const child = w.document;
  const node = child.createElement('div');
  node.id = 'cross-realm-node';
  const result = [child.body.appendChild(node) === node,
    child.getElementById(node.id) === node, document.adoptNode(node) === node,
    node.ownerDocument === document, document.body.appendChild(node) === node,
    document.getElementById(node.id) === node, node instanceof w.Node];
  const get = Object.getOwnPropertyDescriptor(Node.prototype, 'nodeType').get;
  result.push(get.call(node) === 1);
  for (const bad of [Object.create(Node.prototype), new Proxy(node, {}), new MutationObserver(()=>{})]) {
    for (const fn of [() => get.call(bad), () => document.body.appendChild(bad)]) {
      try { fn(); result.push('accepted'); } catch (e) { result.push(e.name); }
    }
  }
  frame.remove();
  result.push(document.getElementById('cross-realm-node') === node, get.call(node) === 1);
  node.remove();
  return result;
})();
const ticks = evidence.ticks = [];
const clock = performance;
const start = clock.now();
const origin = clock.timeOrigin;
clearInterval(setTimeout(() => ticks.push('late'), 0));
setTimeout(function(arg) {
  ticks.push(arg, this === window);
  Promise.resolve().then(() => ticks.push('promise'));
  queueMicrotask(() => ticks.push('microtask'));
  setTimeout(() => ticks.push('child'), 0);
}, 0, 'first');
setTimeout(() => ticks.push('second'), 0);
let count = 0;
const repeating = setInterval(() => {
  if (++count === 2) clearTimeout(repeating);
}, 0);
let depth = 0;
function step() {
  if (++depth < 9) return setTimeout(step, 0);
  evidence.clock = [clock === performance, clock instanceof Performance,
    clock.timeOrigin === origin, clock.now() - start >= 8,
    Math.abs(origin + clock.now() - Date.now()) < 1000, count];
}
setTimeout(step, 0);
{
  const root = document.createElement("div");
  const log = evidence.collections = [];
  const children = root.children, nodes = root.childNodes;
  for (const [id, name] of [["alpha","beta"],["beta","item"],["length","0"],["20","omega"]]) {
    const el = root.appendChild(document.createElement("div"));
    el.id = id;
    el.setAttribute("name", name);
  }
  const desc = Object.getOwnPropertyDescriptor(children, "alpha");
  log.push(Object.keys(children), Object.getOwnPropertyNames(children),
    children.alpha === nodes[0], children.beta === nodes[0], children.length, typeof children.item,
    desc && [desc.enumerable, desc.configurable, desc.writable],
    children[Symbol.iterator] === Array.prototype.values, nodes[Symbol.iterator] === nodes.values,
    Array.from(children, el => el.id));
  children[0].id = "changed";
  children[1].remove();
  log.push(children.alpha === undefined, children.changed === nodes[0],
    Object.getOwnPropertyNames(children), Array.from(nodes, el => el.id));
}
{
  const log = evidence.conversions = [];
  const stop = {};
  try {
    new MutationObserver(() => {}).observe(item, {
      get attributeFilter() {
        log.push(new Event("nested", null).bubbles);
        return (function*() {
          try { yield {toString() { log.push("convert"); throw stop; }}; }
          finally { log.push("close"); }
        })();
      },
      get attributes() { log.push("unexpected"); }
    });
  } catch (error) { log.push(error === stop); }
  const event = new Event("check", {
    get bubbles() { log.push("bubbles"); return true; },
    get cancelable() { log.push("cancelable"); return undefined; }
  });
  log.push(event.bubbles, event.cancelable, event.composed);
}
{
  const root = document.createElement("div");
  const c = root.appendChild(new Comment("a\u{1f600}b"));
  const other = document.createComment(null);
  const log = evidence.comments = [c instanceof Comment, c instanceof CharacterData,
    c.ownerDocument === document, c.nodeName, c.nodeType, c.length, c.substringData(1,2),
    c.textContent, root.textContent, root.children.length, root.childNodes[0] === c,
    new Comment().data, other.data];
  c.data = null;
  log.push(c.data, c.length);
  const frame = document.body.appendChild(document.createElement("iframe"));
  const foreign = new frame.contentWindow.Comment("foreign");
  const foreignIdentity = foreign instanceof frame.contentWindow.Comment && !(foreign instanceof Comment);
  document.adoptNode(foreign);
  log.push(foreignIdentity, foreign.ownerDocument === document, foreign.data,
    foreign instanceof frame.contentWindow.Comment);
  frame.remove();
  for (const fn of [() => Comment(), () => document.createComment()]) {
    try { fn(); log.push("accepted"); } catch (err) { log.push(err.name); }
  }
}
'ready';
