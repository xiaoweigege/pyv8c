"""Metal-backed default 2D canvases (willReadFrequently keeps the CPU surface)."""

import json
import sys

import pytest

from pyv8c.async_api import Browser
from pyv8c.foundation import profile_path, system_fonts

pytestmark = pytest.mark.skipif(
    sys.platform != "darwin", reason="Metal GPU canvases are only built on macOS")

_FNV = """
  const fnv = data => {
    let h = 2166136261 >>> 0;
    for (let i = 0; i < data.length; i++) {
      h ^= data[i]; h = Math.imul(h, 16777619) >>> 0;
    }
    return h.toString(16);
  };
"""

_WORKER_CANVAS = """
  const canvas = new OffscreenCanvas(%(width)d, %(height)d);
  const o = canvas.getContext('2d', %(options)s);
  %(draw)s
  return fnv(o.getImageData(0, 0, %(width)d, %(height)d).data);
"""


def _installed_family(family):
    record = system_fonts.match_family(family)
    return record is not None and system_fonts.file_for(record) is not None


def _font_families_installed():
    return all(_installed_family(name) for name in
               ("Apple Color Emoji", "Times New Roman", "Arial"))


_C1_DRAW = """
  o.textBaseline = 'alphabetic';
  o.fillStyle = '#F0A'; o.fillRect(49, 1, 73, 25);
  const text = 'Quartz glyph job vexd cwm finks' + String.fromCharCode(55357, 56898);
  o.fillStyle = '#3A1'; o.font = '13pt "Times New Roman"'; o.fillText(text, 5, 17);
  o.fillStyle = 'rgba(49, 40, 223, 0.33)'; o.font = '17pt Arial'; o.fillText(text, 7, 25);
"""

_C2_DRAW = """
  o.globalCompositeOperation = 'multiply';
  for (const [color, x, y] of [['#E3E', 55, 55], ['#3EE', 95, 55], ['#EE3', 70, 90]]) {
    o.fillStyle = color; o.beginPath(); o.arc(x, y, 45, 0, 2 * Math.PI, true);
    o.closePath(); o.fill();
  }
  o.fillStyle = '#EA3'; o.arc(65, 65, 65, 0, 2 * Math.PI, true);
  o.arc(65, 65, 30, 0, 2 * Math.PI, true); o.fill('evenodd');
"""


async def _evaluate(script):
    browser = (await Browser(environment=profile_path('darwin'), cache=False,
                             stub_logging='off', real_network=False).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content('<body></body>', url='https://canvas.test/',
                                wait_until='commit'))
        return json.loads(page.evaluate(script))
    finally:
        await browser.close()


async def test_default_canvas_uses_gpu_and_will_read_frequently_stays_cpu():
    if not _font_families_installed():
        pytest.skip("the darwin text faces are not installed")
    out = await _evaluate("(() => {" + _FNV + """
      const maker = (width, height) => () => {
        const canvas = document.createElement('canvas');
        canvas.width = width; canvas.height = height;
        return canvas;
      };
      const run = (spec, options) => {
        const canvas = spec.maker();
        const o = canvas.getContext('2d', options);
        spec.draw(o);
        return fnv(o.getImageData(0, 0, spec.width, spec.height).data);
      };
      const specs = {
        c1: {width: 380, height: 55, maker: maker(380, 55), draw: o => { %s }},
        c2: {width: 131, height: 115, maker: maker(131, 115), draw: o => { %s }},
      };
      const result = {};
      for (const [name, spec] of Object.entries(specs)) {
        result[name] = {
          gpu: run(spec, undefined),
          cpu: run(spec, {willReadFrequently: true}),
        };
      }
      return JSON.stringify(result);
    })()""" % (_C1_DRAW, _C2_DRAW))
    assert out["c1"] == {"gpu": "ba5fc201", "cpu": "f1852b48"}
    assert out["c2"] == {"gpu": "affda975", "cpu": "8cbfa34b"}


async def test_worker_offscreen_canvas_renders_on_gpu_and_cpu():
    browser = (await Browser(real_network=False).__aenter__())
    try:
        page = browser.new_profile().new_page()
        page.evaluate("""window.result = 'pending';
          const source = `
            try {
              const fnv = data => {
                let h = 2166136261 >>> 0;
                for (let i = 0; i < data.length; i++) {
                  h ^= data[i]; h = Math.imul(h, 16777619) >>> 0;
                }
                return h.toString(16);
              };
              const hash = options => {
                const canvas = new OffscreenCanvas(131, 115);
                const o = canvas.getContext('2d', options);
                o.globalCompositeOperation = 'multiply';
                for (const [color, x, y] of [['#E3E', 55, 55], ['#3EE', 95, 55], ['#EE3', 70, 90]]) {
                  o.fillStyle = color; o.beginPath(); o.arc(x, y, 45, 0, 2 * Math.PI, true);
                  o.closePath(); o.fill();
                }
                o.fillStyle = '#EA3'; o.arc(65, 65, 65, 0, 2 * Math.PI, true);
                o.arc(65, 65, 30, 0, 2 * Math.PI, true); o.fill('evenodd');
                return fnv(o.getImageData(0, 0, 131, 115).data);
              };
              postMessage('ok:' + hash(undefined) + ':' + hash({willReadFrequently: true}));
            } catch (error) {
              postMessage('error:' + error.name + ':' + error.message);
            }`;
          const worker = new Worker(URL.createObjectURL(
            new Blob([source], {type: 'text/javascript'})));
          worker.onmessage = event => { window.result = event.data; };
          worker.onerror = event => { window.result = 'worker-error:' + event.message; };
        """)
        (await page.wait_for("result !== 'pending'", timeout=10))
        assert page.evaluate("result") == "ok:affda975:8cbfa34b"
    finally:
        await browser.close()


async def test_gpu_canvas_get_image_data_round_trip_and_resize():
    out = await _evaluate("(() => {" + _FNV + """
      const draw = o => {
        o.clearRect(0, 0, 40, 40);
        o.fillStyle = '#E3E'; o.beginPath();
        o.arc(20, 20, 15, 0, 2 * Math.PI, true); o.closePath(); o.fill();
      };
      const canvas = document.createElement('canvas');
      canvas.width = 40; canvas.height = 40;
      const ctx = canvas.getContext('2d');
      draw(ctx);
      const gpuHash = fnv(ctx.getImageData(0, 0, 40, 40).data);
      canvas.width = 40;
      const cleared = Array.from(ctx.getImageData(0, 0, 40, 40).data.slice(0, 4));
      draw(ctx);
      const afterResize = fnv(ctx.getImageData(0, 0, 40, 40).data);
      const cpu = document.createElement('canvas');
      cpu.width = 40; cpu.height = 40;
      const cpuCtx = cpu.getContext('2d', {willReadFrequently: true});
      draw(cpuCtx);
      const cpuHash = fnv(cpuCtx.getImageData(0, 0, 40, 40).data);
      const data = new ImageData(new Uint8ClampedArray(
        [10, 20, 30, 40, 255, 128, 64, 1, 200, 100, 50, 2, 123, 231, 89, 5]), 4, 1);
      const small = document.createElement('canvas');
      small.width = 4; small.height = 1;
      const smallCtx = small.getContext('2d');
      smallCtx.putImageData(data, 0, 0);
      const roundTrip = Array.from(smallCtx.getImageData(0, 0, 4, 1).data);
      return JSON.stringify({gpuHash, afterResize, cpuHash, cleared, roundTrip});
    })()""")
    assert out["gpuHash"] == out["afterResize"]
    assert out["gpuHash"] != out["cpuHash"]
    assert out["cleared"] == [0, 0, 0, 0]
    assert out["roundTrip"] == [13, 19, 32, 40, 255, 255, 0, 1,
                                255, 128, 0, 2, 102, 255, 102, 5]


async def test_offscreen_transfer_to_image_bitmap_keeps_gpu_surface():
    out = await _evaluate("(() => {" + _FNV + """
      const draw = o => {
        o.fillStyle = '#3EE'; o.beginPath();
        o.arc(20, 20, 15, 0, 2 * Math.PI, true); o.closePath(); o.fill();
      };
      const canvas = new OffscreenCanvas(40, 40);
      const ctx = canvas.getContext('2d');
      draw(ctx);
      const before = fnv(ctx.getImageData(0, 0, 40, 40).data);
      const bitmap = canvas.transferToImageBitmap();
      const cleared = ctx.getImageData(0, 0, 40, 40).data;
      let clearedAlpha = 0;
      for (let i = 3; i < cleared.length; i += 4) clearedAlpha += cleared[i];
      draw(ctx);
      const again = fnv(ctx.getImageData(0, 0, 40, 40).data);
      const reader = new OffscreenCanvas(40, 40)
        .getContext('2d', {willReadFrequently: true});
      reader.drawImage(bitmap, 0, 0);
      const bitmapPixels = reader.getImageData(0, 0, 40, 40).data;
      let bitmapAlpha = 0;
      for (let i = 3; i < bitmapPixels.length; i += 4) bitmapAlpha += bitmapPixels[i];
      return JSON.stringify({before, again, clearedAlpha, bitmapAlpha});
    })()""")
    assert out["before"] == out["again"]
    assert out["clearedAlpha"] == 0
    assert out["bitmapAlpha"] > 0
