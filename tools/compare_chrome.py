"""Local, offline N4 comparison. Capture with Chrome, compare installed wheels separately."""

import argparse
import json
import subprocess
import sys
import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from time import monotonic, sleep
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]

HTML = b"""<!doctype html><html><head><title> N4 &amp; test </title></head>
<body><div id="fixture" data-count="2">one<span>two</span></div>
<script>
  globalThis.sequence = ['inline:' + document.readyState];
  document.addEventListener('DOMContentLoaded', () => sequence.push('dom:' + document.readyState));
  window.addEventListener('load', () => sequence.push('load:' + document.readyState));
</script>
<script defer src="defer.js"></script>
<script src="asset.js"></script>
<script>sequence.push('end:' + document.readyState)</script>
</body></html>"""

PROBE_PAGE = """(() => {
  const el = document.getElementById('fixture');
  const input = new DOMRect(2, 3, -5, 8), clone = DOMRect.fromRect(input);
  const point = DOMPoint.fromPoint({x: 2, y: -3});
  const params = new URLSearchParams('?a=1&b=2'), entries = params.entries();
  const first = entries.next().value;
  params.append('c', '3');
  const next = entries.next().value, appended = entries.next().value;
  const blob = new Blob(['hello', '!']);
  blob.text().then(text => globalThis.n4Text = text);
  const target = new EventTarget(), log = globalThis.n4Events = [];
  target.addEventListener('n4', function (event) {
    log.push(event.target === target && event.currentTarget === this);
    event.preventDefault();
    queueMicrotask(() => log.push('queued'));
    target.dispatchEvent(new Event('nested'));
  }, {once: true});
  target.addEventListener('nested', e => log.push(e.type));
  Promise.resolve().then(() => log.push('promise'));
  log.push(target.dispatchEvent(new Event('n4', {cancelable:true})));
  log.push(target.dispatchEvent(new Event('n4')));
  return JSON.stringify({
    title:document.title, ready:document.readyState, cookie:document.cookie,
    nodes:[document.documentElement.tagName, document.body.tagName, el.tagName,
           el.getAttribute('data-count'), el.textContent, el === document.getElementById('fixture')],
    scripts:globalThis.sequence, event:log, blobSize:blob.size,
    values:[first, next, appended, entries.next().done, params.toString()],
    geometry:[input instanceof DOMRectReadOnly, clone !== input, clone.left, clone.right,
              point.x, point.y, point.z, point.w, point instanceof DOMPointReadOnly]
  });
})()"""


# Use a synchronous starter and poll a JSON snapshot. Playwright would await a
# returned Promise, while the Host returns the immediate JS evaluation result.
PROBE_TIMERS = """(() => {
  const p = performance, origin = p.timeOrigin, start = p.now(), token = {};
  const order = [], times = [];
  const state = globalThis.w3Timers = {
    order, cancelled: 0, strings: 0, ticks: 0, args: true, done: false
  };
  const timeout = setTimeout(() => ++state.cancelled, 0);
  state.empty = setTimeout('') === 0;
  state.errors = [() => setTimeout(), () => setInterval(), () => p.now.call({})].map(run => {
    try { run(); } catch (e) { return e.name; }
    return null;
  });
  setTimeout('globalThis.w3Timers.strings++', 0);
  function repeat(value, n) {
    state.args &&= this === window && value === token && n === 7;
    if (++state.ticks === 3) {
      clearTimeout(interval);
      // Observe past the next nominal interval before taking the final snapshot.
      setTimeout(() => {
        const now = p.now();
        state.clock = [p === window.performance, p instanceof Performance,
          Number.isFinite(origin) && origin > 0 && p.timeOrigin === origin,
          Math.abs(origin + now - Date.now()) < 1000,
          start >= 0 && now > start && times.every((t, i) => t >= (i ? times[i-1] : start) && t <= now)];
        state.done = true;
      }, 12);
    } else if (state.ticks > 3) clearInterval(interval);
  }
  let interval;
  function tick(value, n) {
    times.push(p.now());
    state.args &&= this === window && value === token && n === times.length;
    if (n === 1) {
      order.push('first');
      Promise.resolve().then(() => order.push('first promise'));
      queueMicrotask(() => order.push('first microtask'));
    } else if (n === 2) order.push('second');
    if (n < 10) {
      Promise.resolve().then(() => setTimeout(tick, 0, token, n + 1));
    } else {
      // Both supported Chrome versions clamp from callback seven. Check four
      // accumulated delays, allowing 1 ms for clock coarsening.
      state.clamped = times[9] - times[5] >= 15;
      interval = setInterval(repeat, 0, token, 7);
    }
  }
  const id = setTimeout(tick, 0, token, 1);
  clearInterval(timeout);
  state.ids = Number.isInteger(id) && id > 0 && timeout > 0 && id !== timeout;
  Promise.resolve().then(() => order.push('promise'));
  queueMicrotask(() => order.push('microtask'));
  order.push('sync');
})()"""


PROBE_W0 = """(() => {
  const el = document.getElementById('fixture'), child = el.lastChild;
  const nodes = [el.contains(child), child.contains(el), el.contains(null),
                 el.isSameNode(child.parentNode), el.isSameNode(child), el.isSameNode(null)];
  const marker = {}, reads = [], order = [];
  function caught(run) {
    try { run(); } catch (error) { return error; }
    return null;
  }
  const root = child.getRootNode({get composed() {
    reads.push(el.contains(child));
    return true;
  }});
  const thrown = caught(() => child.getRootNode({get composed() {
    reads.push(child.getRootNode() === document);
    throw marker;
  }}));
  const toggles = [el.toggleAttribute('data-flag'), el.toggleAttribute('data-flag', true),
                   el.toggleAttribute('data-flag', false), el.toggleAttribute('data-flag', undefined),
                   el.hasAttribute('data-flag')];
  const failed = caught(() => el.setAttribute(
    {toString() { order.push('name'); return 'data-count'; }},
    {toString() { order.push('value'); throw marker; }}
  ));
  function exception(e) {
    return e && [e.name, e.code, e instanceof Error, e instanceof DOMException];
  }
  const defaults = new DOMException();
  const invalid = caught(() => el.setAttribute('bad name', 'value'));
  const target = new EventTarget();
  let dispatch;
  target.addEventListener('repeat', event => {
    dispatch = exception(caught(() => target.dispatchEvent(event)));
  }, {once: true});
  target.dispatchEvent(new Event('repeat'));
  el.textContent = null;
  return JSON.stringify({
    nodes, roots:[root === document, reads, thrown === marker], toggles,
    conversion:[order, failed === marker, el.getAttribute('data-count')],
    cleared:[el.textContent, el.firstChild === null, child.getRootNode() === child],
    defaults:[exception(defaults), defaults.message],
    invalid:[exception(invalid), invalid?.message], dispatch
  });
})()"""


PROBE_DOM = """(() => {
  const root = document.body.appendChild(document.createElement('SECTION'));
  const f = document.createDocumentFragment(), a = document.createElement('P');
  const b = document.createElement('p'), box = document.createElement('input');
  const ids = list => Array.from(list, node => node.id);
  function error(run) {
    try { run(); } catch (e) { return [e.name, e.code, e instanceof DOMException]; }
    return null;
  }
  a.id = 'alpha'; b.id = 'beta'; box.id = 'item';
  box.setAttribute('type', 'checkbox'); box.setAttribute('name', 'check');
  a.className = b.className = 'item'; a.extra = 42;
  a.appendChild(document.createTextNode('A'));
  f.append(a, 'gap', b, document.createComment('note'), box);
  const fragment = [f.querySelector('p') === a, root.appendChild(f) === f, f.childNodes.length];
  const list = root.querySelectorAll('p, .item'), live = root.children, nodes = root.childNodes;
  const byTag = root.getElementsByTagName('P'), byClass = root.getElementsByClassName('item');
  const initial = [a instanceof HTMLParagraphElement, document.getElementById('alpha') === a,
    list instanceof NodeList, live instanceof HTMLCollection, live === root.children,
    nodes === root.childNodes, list !== root.querySelectorAll('p, .item'), root.textContent,
    Array.from(nodes, n => n.nodeType), ids(list), ids(byClass), ids(byTag)];
  const desc = key => {
    const d = Object.getOwnPropertyDescriptor(live, key);
    return d && [d.value === live[key], d.writable, d.enumerable, d.configurable];
  };
  const names = document.getElementsByName('check');
  const collection = [names instanceof NodeList, names[0] === box, live.alpha === a, live.check === box, live.namedItem('item') === box,
    typeof live.item, Object.hasOwn(live, 'item'), desc('item'), desc('0'), desc('check'),
    Object.keys(live), Reflect.ownKeys(live), 0 in list, 'alpha' in live, list[20] === undefined,
    list.item(20) === null, Reflect.set(live, 'alpha', 1), Reflect.deleteProperty(list, '0'), list[0] === a,
    list[Symbol.iterator] === Array.prototype.values, live[Symbol.iterator] === Array.prototype.values];
  const queries = [root.querySelector(':scope') === null, a.matches(':scope'), b.closest('section') === root,
    b.closest(':scope') === b, ids(root.querySelectorAll(':scope > p:is(.item):not(#beta)')),
    ids(root.querySelectorAll('p:has(+ p)')), ids(root.querySelectorAll(':nth-child(2 of .item)')),
    ids(root.querySelectorAll('p::before')), box.matches(':checked'),
    a.matches('[id=ALPHA i]'), a.matches(':is(#alpha, [id=alpha s])'), a.matches(':is([id=alpha s])')];
  box.checked = true;
  queries.push(root.querySelector(':checked') === box);
  box.name = 'different';
  collection.push(names.length);
  box.name = 'check';
  collection.push(names[0] === box);
  root.insertBefore(b, a);
  a.className = 'changed'; b.id = 'renamed';
  const moved = [ids(list), ids(byTag), ids(byClass), ids(live), live.renamed === b,
    'beta' in live, root.querySelector('p') === b, b.matches(':nth-child(1)')];
  const errors = [error(() => a.appendChild(root)), error(() => root.removeChild(f)),
    error(() => root.querySelector('p[')), error(() => document.createElement('bad name')),
    error(() => root.querySelector('[id=alpha s]')), error(() => a.matches(':not([id=alpha s])')),
    error(() => document.appendChild(a)), root.contains(a)];
  const copy = a.cloneNode(true), other = document.implementation.createHTMLDocument('other');
  const imported = other.importNode(a, true), text = a.firstChild;
  const cloned = document.cloneNode(true);
  const ownership = [cloned.cookie, cloned.URL === document.URL, cloned.readyState, other.readyState, other.importNode(a, {selfOnly: true}).textContent,
    copy !== a, copy.firstChild !== text, copy.textContent, 'extra' in copy,
    imported.ownerDocument === other, imported.firstChild.ownerDocument === other,
    root.replaceChild(copy, a) === a, a.parentNode === null, other.adoptNode(a) === a,
    text.ownerDocument === other, a.extra, list[0] === a, root.contains(a)];
  other.body.appendChild(a);
  root.replaceChildren(a, 'end');
  ownership.push(other.body.firstChild === null, text.ownerDocument === document, live[0] === a,
                 nodes.length, ids(list), ids(live), root.textContent);
  const select = document.createElement('select'), opt = document.createElement('option');
  select.append(opt); select.disabled = true;
  queries.push(opt.matches(':checked'), opt.matches(':disabled'));
  const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg');
  svg.append(document.createElementNS(ns, 'rect'));
  svg.setAttribute('name', 'check');
  root.append(svg);
  collection.push(names.length);
  queries.push(svg.querySelector('rect').namespaceURI, svg.getElementsByTagNameNS(ns, '*').length);
  root.remove();
  return JSON.stringify({fragment, initial, collection, queries, moved, errors, ownership});
})()"""


# Run before reflection materializes every interface on Window.
PROBE_DEEP = """(() => {
  const desc = Object.getOwnPropertyDescriptor, proto = Object.getPrototypeOf;
  const lazy = ['DOMMatrixReadOnly' in window, delete window.DOMMatrixReadOnly];
  const ctor = desc(window, 'DOMMatrix'), parent = proto(ctor.value);
  lazy.push(ctor.enumerable, ctor.writable, ctor.configurable, ctor.value === window.DOMMatrix,
            parent.name, proto(ctor.value.prototype) === parent.prototype,
            'DOMMatrixReadOnly' in window);
  Object.defineProperty(window, 'DOMMatrixReadOnly', {...ctor, value: parent});

  const rect = new DOMRect(1, 2, 3, 4), p = proto(rect);
  const inherited = [p === DOMRect.prototype, proto(p) === DOMRectReadOnly.prototype,
                     'x' in rect, Object.hasOwn(rect, 'x'), desc(p, 'x').get.call(rect)];
  Object.defineProperty(rect, 'x', {value: 9, configurable: true});
  inherited.push(rect.x, delete rect.x, rect.x, Reflect.set(rect, 'x', 5), rect.x);

  let reads = 0;
  function read() { ++reads; return this === rect; }
  const dynamic = ['extra' in rect, Reflect.set(rect, 'extra', 7), rect.extra, desc(rect, 'extra')];
  Object.defineProperty(rect, 'extra', {get: read, enumerable: false, configurable: true});
  dynamic.push('extra' in rect, desc(rect, 'extra').get === read, reads, rect.extra, reads);
  rect[17] = 'index';
  const indexed = [17 in rect, rect[17], desc(rect, 17), Object.keys(rect), Reflect.ownKeys(rect),
                   delete rect[17], 17 in rect];
  dynamic.push(delete rect.extra, 'extra' in rect, reads);
  Object.defineProperty(p, 'extra', {get: read, configurable: true});
  inherited.push('extra' in rect, desc(rect, 'extra') === undefined, reads, rect.extra, reads,
                 delete p.extra, 'extra' in rect);
  return JSON.stringify({lazy, inherited, dynamic, indexed});
})()"""


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def do_GET(self):
        if self.path == "/start":
            self.send_response(302)
            self.send_header("Location", "/dir/page")
            self.send_header("Set-Cookie", "visible=1; Path=/")
            self.send_header("Set-Cookie", "internal=1; Path=/; HttpOnly")
            self.end_headers()
            return
        if self.path not in ("/dir/page", "/dir/asset.js", "/dir/defer.js"):
            self.send_error(404)
            return
        if set(self.headers.get("Cookie", "").split("; ")) != {"visible=1", "internal=1"}:
            self.send_error(403, "redirect or subresource cookie lost")
            return
        if self.path.endswith(".js"):
            body = b"sequence.push('asset:' + document.getElementById('fixture').textContent)"
            if self.path.endswith("defer.js"):
                body = b"sequence.push('defer:' + document.readyState)"
            mime = "text/javascript"
        else:
            body = HTML
            mime = "text/html"
        self.send_response(200)
        self.send_header("Content-Type", mime + ";charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


@contextmanager
def fixture():
    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        runner = threading.Thread(target=server.serve_forever)
        runner.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/start"
        finally:
            server.shutdown()
            runner.join()


def probe(page, url, reflection, deep_fixture=False):
    page.goto(url)
    extra = {"deep": json.loads(page.evaluate(PROBE_DEEP))} if deep_fixture else {}
    result = json.loads(page.evaluate(PROBE_PAGE))
    after = json.loads(page.evaluate("JSON.stringify(n4Events)"))
    deadline = monotonic() + 5
    while True:
        text = json.loads(page.evaluate("JSON.stringify(globalThis.n4Text ?? null)"))
        if text is not None:
            break
        if monotonic() >= deadline:
            raise TimeoutError("Blob.text() did not resolve")
        sleep(0.01)
    page.evaluate(PROBE_TIMERS)
    deadline = monotonic() + 5
    while True:
        timers = json.loads(page.evaluate("JSON.stringify(w3Timers)"))
        if timers["done"]:
            break
        if monotonic() >= deadline:
            raise TimeoutError(f"Timers did not complete: {timers}")
        sleep(0.01)
    return {
        **extra,
        "page": result,
        "timers": timers,
        "after": after,
        "text": text,
        "w0": json.loads(page.evaluate(PROBE_W0)),
        "dom": json.loads(page.evaluate(PROBE_DOM)),
        "interfaces": json.loads(page.evaluate(reflection)),
    }


def chrome(executable, version, reflection, url, deep_fixture=False):
    from playwright.sync_api import sync_playwright

    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=str(executable.resolve()))
        try:
            if browser.version != version:
                raise ValueError(f"expected {version}, got {browser.version}")
            page = browser.new_page()
            return probe(page, url, reflection, deep_fixture)
        finally:
            browser.close()


def check_trace(page, mode, deep_fixture):
    report = page.trace_report(limit=None)
    batch = page.read_trace()
    assert not batch.dropped and not report.dropped
    assert report.total == len(batch.events) == sum(g.count for g in report.groups)
    assert report.exceptions == sum(e.outcome == "throw" for e in batch.events)
    assert report.unimplemented == sum(
        e.route in ("unimplemented", "unimplemented_promise") for e in batch.events
    )
    assert report.group_count == len(report.groups)
    assert any((g.sample.script or "").endswith("/dir/asset.js") for g in report.groups)
    bindings = [e for e in batch.events if e.route != "property"]
    assert {e.kind for e in bindings} >= {"construct", "method", "get"}
    assert any((e.script or "").endswith("/dir/asset.js") for e in bindings)
    probes = [e for e in batch.events if e.route == "property"]
    assert report.probes == len(probes)
    assert bool(probes) == (mode == "deep")
    assert all(e.outcome == "probe" for e in probes)
    if mode == "deep" and deep_fixture:
        kinds = {e.kind for e in probes if e.interface == "DOMRect" and e.member == "extra"}
        assert kinds >= {"has", "descriptor", "get", "set", "define", "delete"}, kinds


def host(idl, url, trace_mode="off", fixture_name="basic"):
    from pyv8c import Browser

    options = {}
    if trace_mode != "off":
        from pyv8c import TraceConfig

        options["trace"] = TraceConfig(mode=trace_mode)
    deep_fixture = fixture_name == "deep"
    with Browser(idl_path=idl, **options) as browser:
        page = browser.new_profile().new_page()
        result = probe(page, url, sys.stdin.read(), deep_fixture)
        if trace_mode != "off":
            check_trace(page, trace_mode, deep_fixture)
        print(json.dumps(result))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--idl", type=Path, required=True)
    parser.add_argument("--chrome", type=Path, help="Capture a fresh local reference")
    parser.add_argument("--python", type=Path, help="Use pyv8c installed in this interpreter")
    parser.add_argument("--trace-mode", choices=("bindings", "deep"), help="Check host events")
    parser.add_argument("--deep-fixture", action="store_true", help="Compare property semantics")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if not args.chrome and not args.python:
        parser.error("expected --chrome or --python")
    with ZipFile(args.idl) as archive:
        exposure = json.loads(archive.read("exposure.json"))
    version = exposure["chromium_version"]
    realm = next(r for r in exposure["bindings"]["realms"] if r["name"] == "Window")
    names = list(realm["interfaces"])
    sys.path.insert(0, str(ROOT))
    from tools.environment.compare import PROBE

    # Bind the reflection helpers once. Otherwise the diagnostic script itself
    # reads Window.Object / Symbol on every key and exhausts the trace buffer.
    reflection = (
        "(({Object, Reflect, Symbol, String, Array, JSON, globalThis}) => "
        f"{PROBE}({json.dumps(names)}))(globalThis)"
    )
    folder = args.output / version
    if args.deep_fixture:
        folder /= "deep"
    folder.mkdir(parents=True, exist_ok=True)
    reference = folder / "chrome.json"
    with fixture() as url:
        if args.chrome:
            data = chrome(args.chrome, version, reflection, url, args.deep_fixture)
            if set(data["interfaces"]) != set(names):
                raise ValueError("Chrome exposure differs from archive")
            reference.write_text(json.dumps(data), encoding="utf-8")
            print(version, len(names), "interfaces", data["page"], data["after"])
        if not args.python:
            return
        expected = json.loads(reference.read_text(encoding="utf-8"))
        result = subprocess.run(
            [
                str(args.python.resolve()),
                "-I",
                "-X",
                "utf8",
                __file__,
                "host",
                str(args.idl.resolve()),
                url,
                args.trace_mode or "off",
                "deep" if args.deep_fixture else "basic",
            ],
            input=reflection,
            text=True,
            encoding="utf-8",
            stdout=subprocess.PIPE,
            timeout=60,
            check=True,
        )
    actual = json.loads(result.stdout)
    suffix = f"-{args.trace_mode}" if args.trace_mode else ""
    (folder / f"host-{args.python.parents[1].name}{suffix}.json").write_text(
        json.dumps(actual), encoding="utf-8"
    )
    diffs = [
        name for name in names if actual["interfaces"].get(name) != expected["interfaces"][name]
    ]
    if actual != expected:
        for key in ("page", "after", "text", "w0", "dom", "timers", "deep"):
            if actual.get(key) != expected.get(key):
                print(key, "Chrome", expected.get(key), "Host", actual.get(key))
        raise SystemExit(f"{version}: {len(diffs)} differing interfaces: {diffs[:20]}")
    print(
        f"{version}: {len(names)} interfaces, navigation, DOM, geometry, events and timers matched"
    )
    if args.deep_fixture:
        print("Window installation, prototypes and dynamic properties matched")
    if args.trace_mode:
        print(f"Host trace checks passed ({args.trace_mode})")


if __name__ == "__main__":
    if sys.argv[1:2] == ["host"]:
        host(*sys.argv[2:])
    else:
        main()
