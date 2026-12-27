"""Browser semantics that the DataDome captcha environment depends on."""

import json

import pytest

from pyv8c.async_api import Browser


SEL_PROBE = r"""
(() => {
  const out = {};
  const J = document;
  const b = (s) => { const d = J.createElement('div'); d.style.cssText = s; J.documentElement.appendChild(d); return d; };
  const Y = (el) => { el && el.parentNode && el.parentNode.removeChild(el); };
  const L = J.getSelection();
  let y, JD, LI;
  y = J.createElement('iframe');
  y.style.cssText = 'position:fixed;left:-10000px;top:0;width:400px;height:300px;border:0;opacity:0;pointer-events:none';
  y.setAttribute('aria-hidden','true'); y.tabIndex = -1; J.documentElement.appendChild(y);
  JD = y.contentDocument; JD.documentElement.getBoundingClientRect(); LI = JD.getSelection();
  try {
    const H = JD.createElement('div');
    H.style.cssText = 'position:fixed;left:0;top:0;opacity:0;white-space:pre;font:16px monospace';
    H.textContent = 'Pain au chocolat.'; JD.documentElement.appendChild(H);
    const Q = H.firstChild;
    const g = (gran) => { try { LI.collapse(Q, 0); LI.modify('extend', 'forward', gran); return !(LI.focusNode === Q && LI.focusOffset === 0); } catch (e) { return 'err:' + e; } };
    out.g9 = g('documentboundary'); out.t5 = g('sentence');
    LI.collapse(Q, 0); LI.modify('extend', 'forward', 'documentboundary');
    out.g9_state = [LI.anchorNode === Q, LI.anchorOffset, LI.focusNode === Q, LI.focusOffset, LI.type, LI.direction];
    H.remove();
  } catch (e) { out.g9_err = String(e); }
  try {
    const H = JD.createElement('div');
    H.style.cssText = 'position:fixed;left:0;top:0;opacity:0;font:20px monospace;white-space:pre';
    H.contentEditable = 'true'; H.textContent = 'tiramisu'; JD.documentElement.appendChild(H);
    const g = JD.createRange(); g.setStart(H.firstChild, 0); g.setEnd(H.firstChild, 3);
    LI.removeAllRanges(); LI.addRange(g);
    out.x2 = LI.direction; out.x2type = LI.type; out.x2rc = LI.rangeCount;
    H.remove();
  } catch (e) { out.x2_err = String(e); }
  try {
    const H = b('position:fixed;left:0;top:0;opacity:0;font:20px monospace;white-space:pre');
    H.contentEditable = 'true'; H.textContent = 'abc def'; const Q = H.firstChild;
    L.collapse(Q, 0); L.modify('move', 'forward', 'word');
    out.f8 = { fn: L.focusNode === Q, off: L.focusOffset };
    Y(H);
  } catch (e) { out.f8_err = String(e); }
  try {
    const C = b('position:fixed;left:0;top:0;opacity:0;z-index:2147483647;font:20px/20px monospace;white-space:pre;direction:ltr;writing-mode:horizontal-tb;margin:0;padding:0;border:0;background:transparent');
    const e = J.createElement('div'); e.style.cssText = 'width:max-content;padding:40px 0;margin:0'; e.textContent = 'abcdefghij'; C.appendChild(e);
    const M = e.firstChild, a = J.createRange(); a.selectNodeContents(M);
    const o = a.getBoundingClientRect(), n = e.getBoundingClientRect();
    const cp = (P, j) => {
      if (J.elementFromPoint(P, j) !== e) return 'efp=' + String(J.elementFromPoint(P, j));
      const z = J.caretPositionFromPoint(P, j);
      if (!z) return 'null';
      return z.offsetNode === M ? z.offset : 'node=' + (z.offsetNode && z.offsetNode.nodeName);
    };
    out.v = { o: [o.left, o.top, o.width, o.height], v5: cp(o.left + 0.8 * o.width, n.top + 10), v8: cp(o.left + 0.2 * o.width, n.bottom - 10) };
    const z2 = J.caretPositionFromPoint(o.left + 0.5 * o.width, n.top + 50);
    out.v_mid = z2 ? (z2.offsetNode === M ? z2.offset : 'node=') : null;
    const z3 = J.caretRangeFromPoint(o.left + 0.8 * o.width, n.top + 10);
    out.crf = z3 ? [z3.startContainer === M, z3.startOffset] : null;
    Y(C);
  } catch (e) { out.v_err = String(e); }
  try {
    const H = b('position:fixed;left:0;top:0;opacity:0;font:20px monospace');
    H.contentEditable = 'true'; const g = J.createElement('b'); g.textContent = 'ab';
    H.appendChild(g); H.appendChild(J.createTextNode('cd'));
    L.setBaseAndExtent(g.firstChild, 0, H.lastChild, 2);
    out.c8 = J.queryCommandState('bold');
    Y(H);
  } catch (e) { out.c8_err = String(e); }
  try {
    const H = b('position:fixed;left:0;top:0;opacity:0;font:20px monospace;white-space:pre');
    H.contentEditable = 'true'; H.textContent = 'abc def ghi'; const Q = H.firstChild;
    L.setBaseAndExtent(Q, 5, Q, 6); L.modify('extend', 'backward', 'lineboundary');
    out.d7 = { an: L.anchorNode === Q, ao: L.anchorOffset, fn: L.focusNode === Q, fo: L.focusOffset, dir: L.direction };
    Y(H);
  } catch (e) { out.d7_err = String(e); }
  try {
    const H = b('position:fixed;left:0;top:0;opacity:0;font:20px monospace;white-space:pre');
    H.contentEditable = 'true'; H.textContent = 'abc def ghi'; const g = H.firstChild;
    L.setBaseAndExtent(g, 4, g, 7);
    const r = J.execCommand('delete');
    out.z3 = { r, len: H.textContent.length, text: H.textContent };
    Y(H);
  } catch (e) { out.z3_err = String(e); }
  y.remove();
  window.__probe = out;
})();
"""

CSS_PROBE = r"""
(() => {
  const out = {};
  const J = document;
  const b = (s) => { const d = J.createElement('div'); d.style.cssText = s; J.documentElement.appendChild(d); return d; };
  const Y = (el) => { el && el.parentNode && el.parentNode.removeChild(el); };
  try {
    const A = b('position:fixed;left:-10000px;top:0;forced-color-adjust:none;pointer-events:none');
    const E = J.createElement('div'); E.style.cssText = 'color-scheme:dark;outline-color:-webkit-focus-ring-color';
    A.appendChild(E); out.darkRing = getComputedStyle(E).outlineColor;
    const F = J.createElement('div'); F.style.cssText = 'outline-color:-webkit-focus-ring-color';
    A.appendChild(F); out.lightRing = getComputedStyle(F).outlineColor;
    const probe = (word) => {
      const I = J.createElement('div'); I.style.backgroundColor = word; A.appendChild(I);
      return [I.style.backgroundColor, getComputedStyle(I).backgroundColor];
    };
    out.mozDialog = probe('-moz-dialog');
    out.highlight = probe('highlight');
    Y(A);
  } catch (e) { out.err = String(e); }
  try {
    const A = b('position:fixed;left:-10000px;top:0');
    const Q = J.createElement('div'); Q.style.font = 'menu'; Q.textContent = 'x'; A.appendChild(Q);
    const g = getComputedStyle(Q); out.menuFont = [String(g.fontFamily).replace(/["']/g,'').trim(), parseFloat(g.fontSize)];
    Y(A);
  } catch (e) { out.font_err = String(e); }
  try {
    const A = b('position:fixed;left:-10000px;top:0;forced-color-adjust:none');
    const E = J.createElement('input'); E.type = 'range'; A.appendChild(E);
    out.rangeColor = getComputedStyle(E).color;
    Y(A);
  } catch (e) { out.range_err = String(e); }
  try {
    const g = J.createElement('div'); g.style = 'all:unset;display:block;width:15px;height:15px;overflow:scroll;visibility:hidden';
    J.body.appendChild(g);
    out.scroll15 = [getComputedStyle(g).height, getComputedStyle(g).width, g.offsetWidth, g.clientWidth];
    g.remove();
  } catch (e) { out.scroll_err = String(e); }
  try {
    const Q = J.createElement('div');
    Q.style.zIndex = 'calc((log(4.249)*1e15-1446683661132674)*4)';
    J.body.appendChild(Q);
    out.zIndex = getComputedStyle(Q).zIndex;
    Q.remove();
  } catch (e) { out.z_err = String(e); }
  try {
    const v = J.createElement('video');
    out.canPlay = ['video/3gpp;', 'video/x-matroska;', 'audio/mpegurl;'].map((t) => v.canPlayType(t));
  } catch (e) { out.cpt_err = String(e); }
  window.__probe = out;
})();
"""


async def test_selection_range_caret_and_editing(page):
    await page.set_content('<html><body></body></html>', wait_until='commit')
    page.evaluate(SEL_PROBE)
    out = json.loads(page.evaluate('JSON.stringify(window.__probe)'))
    assert out['g9'] is True and out['t5'] is True
    assert out['g9_state'] == [True, 0, True, 17, 'Range', 'forward']
    assert out['x2'] == 'none' and out['x2type'] == 'Range' and out['x2rc'] == 1
    assert out['f8'] == {'fn': True, 'off': 3}
    assert out['v']['o'][2] > 100 and 20 <= out['v']['o'][3] <= 24
    assert out['v']['v5'] == 0 and out['v']['v8'] == 10 and out['v_mid'] == 5
    assert out['crf'] == [True, 0]
    assert out['c8'] is True
    assert out['d7'] == {'an': True, 'ao': 0, 'fn': True, 'fo': 6, 'dir': 'forward'}
    assert out['z3'] == {'r': True, 'len': 8, 'text': 'abc  ghi'}


async def test_css_system_colors_scrollbar_and_media_types(page):
    await page.set_content('<html><body></body></html>', wait_until='commit')
    page.evaluate(CSS_PROBE)
    out = json.loads(page.evaluate('JSON.stringify(window.__probe)'))
    assert out['darkRing'] == 'rgb(153, 200, 255)'
    assert out['lightRing'] == 'rgb(0, 95, 204)'
    assert out['mozDialog'] == ['', 'rgba(0, 0, 0, 0)']
    assert out['highlight'][0] != ''
    assert out['menuFont'] == ['Arial', 16.0]
    assert out['rangeColor'] == 'rgb(16, 16, 16)'
    assert out['scroll15'] == ['0px', '0px', 15, 0]
    assert out['zIndex'] == '2'
    assert out['canPlay'] == ['maybe', 'maybe', 'maybe']


async def test_svg_data_url_draws_light_color_pixels(page):
    await page.set_content('<html><body></body></html>', wait_until='commit')
    page.evaluate(r"""
      (() => {
        const svg = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><style>rect{fill:rgb(0,255,0)}@media (prefers-color-scheme: dark){rect{fill:rgb(255,0,0)}}</style><rect width='8' height='8'/></svg>";
        const img = new Image();
        img.src = 'data:image/svg+xml,' + encodeURIComponent(svg);
        img.decode().then(() => {
          const c = document.createElement('canvas'); c.width = 1; c.height = 1;
          const ctx = c.getContext('2d'); ctx.drawImage(img, 0, 0, 1, 1);
          window.__probe = { done: true, data: Array.from(ctx.getImageData(0, 0, 1, 1).data), nw: img.naturalWidth, nh: img.naturalHeight };
        }, (e) => { window.__probe = { err: String(e) }; });
      })();
    """)
    await page.sleep(0.5)
    out = json.loads(page.evaluate('JSON.stringify(window.__probe)'))
    assert out == {'done': True, 'data': [0, 255, 0, 255], 'nw': 8, 'nh': 8}


HASH_JS = r"""
if (!window.__hashes) window.__hashes = [];
function cap(label) {
  const old = Error.prepareStackTrace;
  Error.prepareStackTrace = function(e, cs) { return cs.map(c => [label, typeof c.getScriptHash === 'function' ? c.getScriptHash() : 'nofn']); };
  const g = {};
  Error.captureStackTrace(g);
  const frames = g.stack;
  Error.prepareStackTrace = old;
  if (Array.isArray(frames)) window.__hashes.push(...frames);
}
"""
SAME_JS = HASH_JS + "cap('same-ext');"
CROSS_JS = HASH_JS + "cap('cross-ext');"
HASH_HTML = """<!doctype html><html><head>
<script>%s cap('inline-head');</script>
<script src="http://127.0.0.1:8123/a.js"></script>
<script src="http://127.0.0.1:8124/b.js"></script>
</head><body>ok</body></html>""" % HASH_JS


async def test_script_hash_is_empty_for_cross_origin_script():
    pytest.importorskip("pyv8c.pyv8", reason="native pyv8 extension is not importable")

    def load(url, request):
        u = str(url)
        resources = {
            'http://127.0.0.1:8123/': ('text/html', HASH_HTML),
            'http://127.0.0.1:8123/a.js': ('text/javascript', SAME_JS),
            'http://127.0.0.1:8124/b.js': ('text/javascript', CROSS_JS),
        }
        if u not in resources:
            return {'status': 404, 'url': u, 'body': '', 'headers': {}}
        ctype, body = resources[u]
        return {'status': 200, 'url': u, 'body': body, 'headers': {'content-type': ctype}}

    browser = await Browser(real_network=False, stub_logging='off', resource_loader=load).__aenter__()
    try:
        page = browser.new_profile().new_page()
        await page.goto('http://127.0.0.1:8123/')
        await page.run_until_idle(timeout=2)
        rows = json.loads(page.evaluate('JSON.stringify(window.__hashes)'))
    finally:
        await browser.close()
    hashes = {}
    for label, digest in rows:
        hashes.setdefault(label, digest)
    assert hashes['inline-head'] != ''
    assert hashes['same-ext'] != ''
    assert hashes['cross-ext'] == ''


def _datadome_flow_module():
    import importlib.util
    from pathlib import Path

    pytest.importorskip("loguru")
    pytest.importorskip("pyv8c.pyv8")
    path = Path(__file__).resolve().parents[3] / "examples/datadome/datadome_flow.py"
    spec = importlib.util.spec_from_file_location("datadome_flow_test", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_datadome_resources_are_allowed_before_path_filtering():
    flow = _datadome_flow_module()
    seen = {"tags": None}
    url = "https://www.norauto.fr/"

    def allowed(request_url, request=None):
        return flow.allow_request(request_url, request or {"method": "GET", "body": None},
                                  url=url, seen=seen)

    # DataDome's own hosts are never filtered by the site's path prefixes.
    assert allowed("https://static.captcha-delivery.com/common/style.css") is None
    assert allowed("https://ct.captcha-delivery.com/captcha/assets/logo.png") is None
    assert allowed("https://geo.captcha-delivery.com/captcha/check") is None
    assert allowed("https://assets.adobedtm.com/launch-example.min.js") is None
    # The site's own matching paths are still blocked, as is any other dependency.
    assert allowed("https://www.norauto.fr/common/app.js") is False
    assert allowed("https://www.norauto.fr/captcha/assets/a.js") is False
    assert allowed("https://www.norauto.fr/static/app.js") is False
    assert allowed("https://www.norauto.fr/?dd_referrer=https%3A%2F%2Fexample.test") is None


async def test_a_learned_http1_origin_drops_h2_only_headers():
    from pyv8c import NetworkResponse

    seen = []

    def loader(url, request):
        seen.append(dict(request.get("headers", {})))
        return NetworkResponse(str(url), 200, "OK", {"content-type": "text/html"},
                               "<html><body>captcha</body></html>", http_version="http/1.1")

    browser = await Browser(real_network=False, stub_logging="off",
                            resource_loader=loader).__aenter__()
    try:
        page = browser.new_profile().new_page()
        await page.goto("https://geo.captcha-delivery.com/captcha/")
        await page.goto("https://geo.captcha-delivery.com/captcha/check")
        first, second = seen[-2:]
        # Before the first answer only the scheme can guide the guess.
        assert first.get("Priority") == "u=0, i"
        assert "Connection" not in first
        # Once the origin answers over HTTP/1.1 the next request is written for it.
        assert "Priority" not in second
        assert second.get("Connection") == "keep-alive"
    finally:
        await browser.close()


async def test_reload_and_script_navigation_send_chrome_fetch_metadata():
    from urllib.parse import urlsplit

    from pyv8c.web.fetch.response import Response

    seen = []

    def loader(url, request):
        seen.append((str(url), {k.lower(): v for k, v in request.get("headers", {}).items()}))
        return Response("<html><body style='height:100vh'><p>page</p></body></html>",
                        {"url": str(url), "headers": {"content-type": "text/html"}})

    async def next_request(page, path, before):
        for _ in range(200):
            matches = [headers for url, headers in seen[before:] if urlsplit(url).path == path]
            if matches:
                return matches[0]
            await page.sleep(.02)
        raise AssertionError(f"no new request for {path}")

    browser = await Browser(real_network=False, stub_logging="off",
                            resource_loader=loader).__aenter__()
    try:
        page = browser.new_profile().new_page()
        await page.goto("http://example.test/page")

        # A script navigation without user activation carries neither header.
        before = len(seen)
        page.evaluate("location.replace('/replaced')")
        headers = await next_request(page, "/replaced", before)
        assert "sec-fetch-user" not in headers
        assert "cache-control" not in headers

        # A reload revalidates the document and stays without user activation.
        before = len(seen)
        page.evaluate("location.reload()")
        headers = await next_request(page, "/replaced", before)
        assert headers.get("cache-control") == "max-age=0"
        assert "sec-fetch-user" not in headers

        # After a trusted click the reload and later script navigation carry it.
        await page.mouse.click(10, 50)
        before = len(seen)
        page.evaluate("location.reload()")
        headers = await next_request(page, "/replaced", before)
        assert headers.get("cache-control") == "max-age=0"
        assert headers.get("sec-fetch-user") == "?1"

        await page.mouse.click(10, 50)
        before = len(seen)
        page.evaluate("location.replace('/next')")
        headers = await next_request(page, "/next", before)
        assert headers.get("sec-fetch-user") == "?1"
        assert "cache-control" not in headers
    finally:
        await browser.close()


async def test_leading_css_comment_does_not_discard_following_rule(page):
    await page.set_content("""<!doctype html><html><head><style>
    /* General font handling */
    *, *::before, *::after
    {
        font-family : Roboto, Verdana, Arial;
        font-weight : 400;
        color       : #000000;
    }
    </style></head><body><input id="range" type="range"></body></html>""",
                           wait_until="commit")
    out = json.loads(page.evaluate("""JSON.stringify((() => {
      const style = getComputedStyle(document.getElementById('range'));
      return { color: style.color, background: style.backgroundColor };
    })())"""))
    assert out == {'color': 'rgb(0, 0, 0)', 'background': 'rgb(255, 255, 255)'}


async def test_form_control_default_backgrounds_match_chrome(page):
    await page.set_content("<!doctype html><html><body></body></html>", wait_until="commit")
    out = json.loads(page.evaluate("""JSON.stringify((() => {
      const wrap = document.createElement('div');
      wrap.style.cssText = 'position:fixed;left:-10000px;top:0';
      document.documentElement.appendChild(wrap);
      const read = (tag, type) => {
        const el = document.createElement(tag);
        if (type) el.type = type;
        wrap.appendChild(el);
        const value = getComputedStyle(el).backgroundColor;
        el.remove();
        return value;
      };
      const result = {
        text: read('input', 'text'), range: read('input', 'range'),
        date: read('input', 'date'), number: read('input', 'number'),
        file: read('input', 'file'), checkbox: read('input', 'checkbox'),
        button: read('input', 'button'), select: read('select'),
        textarea: read('textarea'), control: read('button'),
      };
      wrap.remove();
      return result;
    })())"""))
    assert out == {
        'text': 'rgb(255, 255, 255)', 'range': 'rgb(255, 255, 255)',
        'date': 'rgb(255, 255, 255)', 'number': 'rgb(255, 255, 255)',
        'file': 'rgba(0, 0, 0, 0)', 'checkbox': 'rgba(0, 0, 0, 0)',
        'button': 'rgb(239, 239, 239)', 'select': 'rgb(255, 255, 255)',
        'textarea': 'rgb(255, 255, 255)', 'control': 'rgb(239, 239, 239)',
    }
