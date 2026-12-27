"""A canvas measures text with the same font table the layout does.

``measureText`` is a page-readable measurement, so it reads the profile's fonts too: a
canvas width and the width of the same text in a box have to agree, or a page can tell
one engine from another by comparing them.
"""

import pytest

from pyv8c.async_api import Browser
from pyv8c.foundation import system_fonts
from pyv8c.foundation import text as text_engine
from pyv8c.foundation.environment import PROFILE, BrowserEnvironment, profile_path
from pyv8c.web.dom import font_measurement

TEXT = "mmmmmmmmmm"

MEASURE = """
(() => {
  const ctx = document.createElement('canvas').getContext('2d');
  ctx.font = %s;
  return ctx.measureText(%s).width;
})()
"""


async def _measure(environment=None, font='16px "Arial"'):
    import json

    browser = (await Browser(cache=False, stub_logging="off", real_network=False,
                      environment=environment).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="http://canvas.test/", wait_until="commit"))
        return page.evaluate(MEASURE % (json.dumps(font), json.dumps(TEXT)))
    finally:
        (await browser.close())


def _latin_family():
    record = next((item for item in system_fonts.records()
                   if item.family and item.path and item.style == "Regular"), None)
    if record is None:
        pytest.skip("this machine has no regular face to measure with")
    return record.family


async def test_a_canvas_width_is_the_width_the_same_text_has_in_a_box():
    family = _latin_family()
    windows = BrowserEnvironment.from_file(PROFILE)
    measured = (await _measure(environment=windows, font=f'16px "{family}"'))
    expected = font_measurement.text_width(TEXT, {"font-size": "16px", "font-family": family},
                                 windows)
    assert measured == pytest.approx(expected, abs=0.5), (measured, expected)


async def test_a_canvas_follows_a_profile_that_carries_its_own_fonts():
    """The point of the shared table: a profile changes what a canvas measures, too."""
    fake = {"postscript_name": "FakeOnly-Regular", "full_name": "FakeOnly",
            "family": "FakeOnly", "style": "Regular",
            "path": r"C:\Windows\Fonts\consola.ttf", "index": 0}
    environment = BrowserEnvironment({"fonts.records": [fake]})
    measured = (await _measure(environment={"fonts.records": [fake]}, font='16px "FakeOnly"'))
    expected = font_measurement.text_width(TEXT, {"font-size": "16px", "font-family": "FakeOnly"},
                                 environment)
    assert measured == pytest.approx(expected, abs=0.5), (measured, expected)
    # The same canvas with the machine's own table measures something else for that name:
    # it has no such face, so the default family stands in.
    assert (await _measure(font='16px "FakeOnly"')) != pytest.approx(measured, abs=0.5)


async def test_a_family_no_table_knows_uses_the_environment_default():
    """The configured browser default supplies the fallback for an unknown family."""
    windows = BrowserEnvironment.from_file(PROFILE)
    record = font_measurement._face_for(["sans-serif"], windows)
    if system_fonts.file_for(record) is None:
        pytest.skip("the profile default face is not installed")
    unknown = (await _measure(environment=windows, font='16px "Definitely Not A Font 123"'))
    standard = (await _measure(environment=windows, font='16px sans-serif'))
    assert unknown == pytest.approx(standard, abs=1e-9)


async def test_canvas_default_font_uses_chrome_fractional_advance_precision():
    if not any(record.family == 'Noto Sans SC' and record.path for record in system_fonts.records()):
        pytest.skip('Noto Sans SC is not installed')
    browser = (await Browser(
        real_network=False, stub_logging='off',
        environment=BrowserEnvironment.from_file(PROFILE),
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        assert page.evaluate('''(() => {
          const ctx = document.createElement('canvas').getContext('2d');
          return ['', ' ', 'm', 'mm'].map(value => ctx.measureText(value).width);
        })()''') == [0, 2.239990234375, 9.259994506835938, 18.519989013671875]
    finally:
        (await browser.close())


async def test_canvas_truncates_a_fractional_font_size_to_hundredths():
    """Chrome's canvas quantizes the computed size to 1/100 px before shaping."""
    if not any(record.family == 'Noto Sans SC' and record.path for record in system_fonts.records()):
        pytest.skip('Noto Sans SC is not installed')
    browser = (await Browser(
        real_network=False, stub_logging='off',
        environment=BrowserEnvironment.from_file(PROFILE),
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        assert page.evaluate('''(() => {
          const canvas = document.createElement('canvas');
          const ctx = canvas.getContext('2d');
          const measure = size => {
            ctx.font = size + 'px "Noto Sans SC"';
            return ctx.measureText('mmmmmmmmmm').width;
          };
          const draw = size => {
            canvas.width = 400; canvas.height = 80;
            ctx.font = size + 'px "Noto Sans SC"';
            ctx.fillText('mmmmmmmmmm', 0, 40);
            return canvas.toDataURL();
          };
          return {
            same: measure(22.127) === measure(22.12),
            other: measure(22.16) !== measure(22.12),
            draw: draw(22.127) === draw(22.12),
            drawOther: draw(22.16) !== draw(22.12),
          };
        })()''') == {"same": True, "other": True, "draw": True, "drawOther": True}
    finally:
        (await browser.close())


async def test_a_point_size_is_read_as_pixels_at_96_dpi():
    """``12pt`` is 16px, which is the conversion the layout uses as well."""
    assert (await _measure(font='12pt "Arial"')) == pytest.approx(
        (await _measure(font='16px "Arial"')), abs=0.5)


BOXES = """
(() => {
  const ctx = document.createElement('canvas').getContext('2d');
  ctx.font = %s;
  const m = ctx.measureText(%s);
  return { width: m.width, left: m.actualBoundingBoxLeft, right: m.actualBoundingBoxRight,
           ascent: m.actualBoundingBoxAscent, descent: m.actualBoundingBoxDescent,
           fontAscent: m.fontBoundingBoxAscent, fontDescent: m.fontBoundingBoxDescent,
           emAscent: m.emHeightAscent, emDescent: m.emHeightDescent,
           hanging: m.hangingBaseline, alphabetic: m.alphabeticBaseline,
           ideographic: m.ideographicBaseline };
})()
"""


async def _boxes(font, text=TEXT, environment=None):
    import json

    if environment is None:
        environment = BrowserEnvironment.from_file(PROFILE)
    browser = (await Browser(
        cache=False, stub_logging="off", real_network=False,
        environment=environment,
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="http://canvas.test/", wait_until="commit"))
        return page.evaluate(BOXES % (json.dumps(font), json.dumps(text)))
    finally:
        (await browser.close())


async def test_the_boxes_come_from_the_face_that_was_measured_with():
    family = _latin_family()
    # The family comes from this machine. Measure it with the host table, which names it.
    host = BrowserEnvironment.from_file(profile_path())
    answer = (await _boxes(f'16px "{family}"', environment=host))
    record = font_measurement._face_for([family], host)
    path = system_fonts.file_for(record)
    assert path is not None
    found = text_engine.metrics(path, index=record.index, size=16.0)
    assert answer["fontAscent"] == found.ascent, answer
    assert answer["fontDescent"] == found.descent, answer
    assert answer["ascent"] > 0, answer
    # The ink is the glyphs' own box counted from the origin, so its right edge lands on
    # either side of the advance: Chrome reads 1..9 for "x" and a right edge past the advance
    # for Times.  Hinting is on this engine's not-aligned list, so the box is held to the
    # relation rather than to the last decimal Chrome reports.
    assert -2 <= answer["left"] <= 2, answer
    assert answer["right"] >= answer["width"] - 2, answer


async def test_a_profile_family_without_a_local_file_still_reports_its_font_box():
    """Segoe UI is in the Windows catalog. Without the file, the box is the local fallback."""
    answer = (await _boxes('16px "Segoe UI"', text="H"))
    assert answer["width"] > 0, answer
    assert answer["fontAscent"] > 0, answer


async def test_an_empty_run_has_the_face_box_and_no_ink():
    answer = (await _boxes('16px "Arial"', text=""))
    assert answer["width"] == 0 and answer["ascent"] == 0 and answer["descent"] == 0, answer
    assert answer["fontAscent"] > 0, answer


async def test_the_baselines_follow_the_font_metrics():
    """Chrome 159 reports hanging at 0.8 of the ascent, alphabetic at zero and the
    ideographic baseline at the font's own descent; the em-height pair stays undefined."""
    answer = (await _boxes('16px "Arial"'))
    assert answer["hanging"] == pytest.approx(11.2, abs=1e-6), answer
    assert answer["alphabetic"] == 0, answer
    assert answer["ideographic"] == -3, answer
    assert not isinstance(answer["emAscent"], (int, float)), answer
    assert not isinstance(answer["emDescent"], (int, float)), answer


INK = """
(() => {
  const canvas = document.createElement('canvas');
  canvas.width = 80; canvas.height = 40;
  const ctx = canvas.getContext('2d');
  ctx.font = '14px "Arial"';
  ctx.textBaseline = %s;
  ctx.textAlign = %s;
  ctx.fillStyle = '#000';
  ctx.fillText('Hxg', %d, 20);
  const data = ctx.getImageData(0, 0, 80, 40).data;
  let minX = 999, minY = 999, maxX = -1, maxY = -1;
  for (let y = 0; y < 40; y++) {
    for (let x = 0; x < 80; x++) {
      if (data[(y * 80 + x) * 4 + 3] > 32) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
  }
  return [minX, minY, maxX, maxY];
})()
"""


async def _ink(baseline="alphabetic", align="left", x=4):
    import json

    browser = (await Browser(cache=False, stub_logging="off", real_network=False).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="http://canvas.test/", wait_until="commit"))
        return page.evaluate(INK % (json.dumps(baseline), json.dumps(align), x))
    finally:
        (await browser.close())


async def test_text_baseline_names_where_the_run_sits():
    """``top`` puts the em box's top at *y*; ``alphabetic`` puts the baseline there."""
    alphabetic = (await _ink("alphabetic"))
    top = (await _ink("top"))
    assert 5 <= alphabetic[1] <= 16, alphabetic
    assert 17 <= top[1] <= 23, top
    assert top[1] - alphabetic[1] >= 6, (alphabetic, top)


async def test_text_align_names_where_the_run_ends():
    left = (await _ink("alphabetic", "left", 4))
    right = (await _ink("alphabetic", "right", 60))
    center = (await _ink("alphabetic", "center", 40))
    assert abs(left[0] - 4) <= 2, left
    assert abs(right[2] - 60) <= 2, right
    assert abs((center[0] + center[2]) / 2 - 40) <= 3, center


async def test_a_canvas_font_reads_back_serialized():
    """``ctx.font`` answers the shorthand Chrome would print, not what was assigned."""
    script = """(() => {
      const ctx = document.createElement('canvas').getContext('2d');
      const out = [];
      for (const font of ['14px "Arial"', 'bold 14px "Times New Roman"', '10px sans-serif']) {
        ctx.font = font;
        out.push(ctx.font);
      }
      return out;
    })()"""
    browser = (await Browser(cache=False, stub_logging="off", real_network=False).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="http://canvas.test/", wait_until="commit"))
        assert page.evaluate(script) == [
            "14px Arial", 'bold 14px "Times New Roman"', "10px sans-serif"]
    finally:
        (await browser.close())


@pytest.mark.parametrize(('styles', 'weight', 'slant', 'expected'), [
    (['UltraLight', 'Light', 'Regular', 'Medium'], '400', 'normal', 'Regular'),
    (['Condensed Bold', 'Bold', 'ExtraBold', 'Black'], '700', 'normal', 'Bold'),
    (['Light Italic', 'Regular', 'Italic'], '400', 'italic', 'Italic'),
    (['Regular', 'Medium', 'Bold'], '450', 'normal', 'Medium'),
    (['Light', 'Regular', 'Bold'], '500', 'normal', 'Regular'),
    (['Light', 'Regular', 'Bold'], '600', 'normal', 'Bold'),
    (['Bold', 'Regular', 'Italic'], '700', 'italic', 'Italic'),
])
def test_font_subfamily_matches_weight_slant_and_normal_stretch(styles, weight, slant, expected):
    table = tuple(system_fonts.FontRecord(name, name, 'Example', name, '') for name in styles)
    selected = font_measurement._face_in(table, 'Example', weight, slant)
    assert selected.style == expected
    assert font_measurement._face_in(tuple(reversed(table)), 'Example', weight, slant) == selected


def _installed_family(family):
    record = system_fonts.match_family(family)
    return record is not None and system_fonts.file_for(record) is not None


async def _canvas_eval(script):
    import json

    browser = (await Browser(environment=profile_path("darwin"),
                             cache=False, stub_logging="off",
                             real_network=False).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="http://canvas.test/",
                                wait_until="commit"))
        return json.loads(page.evaluate(script))
    finally:
        (await browser.close())


async def test_fill_and_stroke_text_honour_max_width_like_chrome():
    if not (_installed_family("PingFang SC") and _installed_family("Arial")):
        pytest.skip("the darwin default fallback face is not installed")
    out = await _canvas_eval(r"""
(() => {
  const fnv = data => {
    let h = 2166136261 >>> 0;
    for (let i = 0; i < data.length; i++) {
      h ^= data[i]; h = Math.imul(h, 16777619) >>> 0;
    }
    return h.toString(16);
  };
  const stats = (align, fill, stroke, mode, mw) => {
    const canvas = document.createElement('canvas');
    canvas.width = 300; canvas.height = 300;
    const ctx = canvas.getContext('2d', {willReadFrequently: true});
    ctx.textAlign = align;
    ctx.font = '200px aafakefontaa';
    if (fill === 'gradient') {
      const g = ctx.createRadialGradient(0, 269, 76, 149, 80, 275);
      g.addColorStop(0, '#66991A'); g.addColorStop(1, '#9900B3');
      ctx.fillStyle = g;
    } else {
      ctx.fillStyle = fill;
    }
    ctx.shadowBlur = 17; ctx.shadowColor = '#FFB399';
    if (stroke) { ctx.lineWidth = 3; ctx.strokeStyle = '#123456'; }
    const draw = d => {
      if (stroke) {
        if (mode === 'omitted') ctx.strokeText('IuZu', 150, 158);
        else ctx.strokeText('IuZu', 150, 158, d);
      } else {
        if (mode === 'omitted') ctx.fillText('IuZu', 150, 158);
        else ctx.fillText('IuZu', 150, 158, d);
      }
    };
    if (mode === 'omitted') draw();
    else draw(mw);
    const data = ctx.getImageData(0, 0, 300, 300).data;
    let alpha = 0, minX = 300, minY = 300, maxX = -1, maxY = -1;
    for (let y = 0; y < 300; y++) for (let x = 0; x < 300; x++) {
      const i = (y * 300 + x) * 4, a = data[i + 3];
      if (a) {
        alpha += a;
        if (x < minX) minX = x; if (x > maxX) maxX = x;
        if (y < minY) minY = y; if (y > maxY) maxY = y;
      }
    }
    return {hash: fnv(data), alpha, bbox: [minX, minY, maxX, maxY]};
  };
  const out = {
    omitted: stats('left', '#123456', false, 'omitted'),
    undefined: stats('left', '#123456', false, 'value', undefined),
    zero: stats('left', '#123456', false, 'value', 0),
    negative: stats('left', '#123456', false, 'value', -1),
    nan: stats('left', '#123456', false, 'value', NaN),
    infinity: stats('left', '#123456', false, 'value', Infinity),
    left: stats('left', '#123456', false, 'value', 91),
    center: stats('center', '#123456', false, 'value', 91),
    right: stats('right', '#123456', false, 'value', 91),
    leftGradient: stats('left', 'gradient', false, 'value', 91),
    centerGradient: stats('center', 'gradient', false, 'value', 91),
    rightGradient: stats('right', 'gradient', false, 'value', 91),
    stroke: stats('left', '#123456', true, 'value', 91),
  };
  return JSON.stringify(out);
})()
""")
    assert out["undefined"] == out["omitted"]
    assert out["omitted"] == {
        "hash": "74097dc7", "alpha": 2322139, "bbox": [144, 0, 299, 180]}
    empty = {"hash": "2ba02c5", "alpha": 0, "bbox": [300, 300, -1, -1]}
    for key in ("zero", "negative", "nan", "infinity"):
        assert out[key] == empty, key
    assert out["left"] == {
        "hash": "fb8272c1", "alpha": 1734581, "bbox": [132, 0, 258, 179]}
    assert out["center"] == {
        "hash": "496231b6", "alpha": 1734483, "bbox": [87, 0, 213, 179]}
    assert out["right"] == {
        "hash": "efb1e81", "alpha": 1734581, "bbox": [41, 0, 167, 179]}
    assert out["leftGradient"] == {
        "hash": "3bdef349", "alpha": 1756225, "bbox": [132, 0, 258, 179]}
    assert out["centerGradient"] == {
        "hash": "d3e6a269", "alpha": 1755771, "bbox": [87, 0, 213, 179]}
    assert out["rightGradient"] == {
        "hash": "1b4a84a9", "alpha": 1756225, "bbox": [41, 0, 167, 179]}
    assert out["stroke"] == {
        "hash": "9a94ea1f", "alpha": 589528, "bbox": [134, 0, 257, 180]}


async def test_quoted_generic_family_stays_a_literal_family():
    if not all(_installed_family(name) for name in
               ("PingFang SC", "Songti SC", "Menlo", "Times New Roman")):
        pytest.skip("the darwin family set is not installed")
    out = await _canvas_eval(r"""
(() => {
  const ctx = document.createElement('canvas').getContext('2d');
  const fonts = [
    '16px serif', '16px "serif"',
    '16px monospace', '16px "monospace"',
    '16px sans-serif', '16px "sans-serif"',
    '16px "Times New Roman"', '16px Times New Roman',
  ];
  const read = [], widths = {};
  for (const font of fonts) {
    ctx.font = font;
    read.push(ctx.font);
    widths[font] = ctx.measureText('mmmmmmmmmmlli WAVE ava').width;
  }
  return JSON.stringify({read, widths});
})()
""")
    assert out["read"] == [
        "16px serif", '16px "serif"',
        "16px monospace", '16px "monospace"',
        "16px sans-serif", '16px "sans-serif"',
        '16px "Times New Roman"', '16px "Times New Roman"',
    ]
    widths = out["widths"]
    assert widths['16px "serif"'] == widths["16px sans-serif"]
    assert widths['16px "monospace"'] == widths["16px sans-serif"]
    assert widths["16px serif"] != widths['16px "serif"']
    assert widths["16px monospace"] != widths['16px "monospace"']
    assert widths['16px "Times New Roman"'] == widths["16px Times New Roman"]


async def test_canvas_measure_text_does_not_kern_across_spaces():
    if not _installed_family("Times New Roman"):
        pytest.skip("Times New Roman is not installed")
    out = await _canvas_eval(r"""
(() => {
  const ctx = document.createElement('canvas').getContext('2d');
  ctx.font = '16px "Times New Roman"';
  const width = text => ctx.measureText(text).width;
  return JSON.stringify({
    space: width(' '), W: width('W'), T: width('T'), A: width('A'), V: width('V'),
    spacedW: width(' W'), trailingT: width('T '), spacedA: width('A '),
    av: width('AV'),
  });
})()
""")
    assert out["spacedW"] == pytest.approx(out["space"] + out["W"], abs=1e-6)
    assert out["trailingT"] == pytest.approx(out["T"] + out["space"], abs=1e-6)
    assert out["spacedA"] == pytest.approx(out["A"] + out["space"], abs=1e-6)
    assert out["av"] < out["A"] + out["V"]


async def test_color_emoji_uses_coretext_glyph_rect_size_and_baseline():
    if not (_installed_family("Apple Color Emoji") and
            _installed_family("PingFang SC")):
        pytest.skip("Apple Color Emoji is not installed")
    out = await _canvas_eval(r"""
(() => {
  const fnv = data => {
    let h = 2166136261 >>> 0;
    for (let i = 0; i < data.length; i++) {
      h ^= data[i]; h = Math.imul(h, 16777619) >>> 0;
    }
    return h.toString(16);
  };
  const result = {};
  for (const size of [12, 16, 20, 26, 32, 64]) {
    const canvas = document.createElement('canvas');
    canvas.width = 120; canvas.height = 120;
    const ctx = canvas.getContext('2d', {willReadFrequently: true});
    ctx.font = size + 'px sans-serif';
    ctx.fillText('😃', 20, 80);
    const data = ctx.getImageData(0, 0, 120, 120).data;
    let alpha = 0, minX = 120, minY = 120, maxX = -1, maxY = -1;
    for (let y = 0; y < 120; y++) for (let x = 0; x < 120; x++) {
      const i = (y * 120 + x) * 4, a = data[i + 3];
      if (a) {
        alpha += a;
        if (x < minX) minX = x; if (x > maxX) maxX = x;
        if (y < minY) minY = y; if (y > maxY) maxY = y;
      }
    }
    result[size] = {hash: fnv(data), alpha, bbox: [minX, minY, maxX, maxY]};
  }
  return JSON.stringify(result);
})()
""")
    assert out == {
        "12": {"hash": "b5cce13b", "alpha": 35991, "bbox": [20, 68, 34, 82]},
        "16": {"hash": "b8d494c3", "alpha": 66360, "bbox": [20, 64, 39, 83]},
        "20": {"hash": "9083234b", "alpha": 79022, "bbox": [20, 61, 41, 82]},
        "26": {"hash": "a34992e6", "alpha": 112076, "bbox": [21, 58, 44, 82]},
        "32": {"hash": "debcc0b7", "alpha": 169771, "bbox": [20, 52, 51, 83]},
        "64": {"hash": "8558134f", "alpha": 678893, "bbox": [20, 24, 83, 87]},
    }


async def test_worker_canvas_text_fingerprint_uses_gpu_unless_will_read_frequently():
    if not all(_installed_family(name) for name in
               ("Apple Color Emoji", "Times New Roman", "Arial", "PingFang SC")):
        pytest.skip("the darwin text faces are not installed")
    out = await _canvas_eval(r"""
(() => {
  const fnv = data => {
    let h = 2166136261 >>> 0;
    for (let i = 0; i < data.length; i++) {
      h ^= data[i]; h = Math.imul(h, 16777619) >>> 0;
    }
    return h.toString(16);
  };
  const run = (makeCanvas, wrf) => {
    const canvas = makeCanvas();
    canvas.width = 380; canvas.height = 55;
    const ctx = canvas.getContext('2d', wrf ? {willReadFrequently: true} : undefined);
    ctx.textBaseline = 'alphabetic';
    ctx.fillStyle = '#F0A'; ctx.fillRect(49, 1, 73, 25);
    const text = 'Quartz glyph job vexd cwm finks' + String.fromCharCode(55357, 56898);
    ctx.fillStyle = '#3A1';
    ctx.font = '13pt "Times New Roman"';
    ctx.fillText(text, 5, 17);
    ctx.fillStyle = 'rgba(49, 40, 223, 0.33)';
    ctx.font = '17pt Arial';
    ctx.fillText(text, 7, 25);
    return fnv(ctx.getImageData(0, 0, 380, 55).data);
  };
  return JSON.stringify({
    html_gpu: run(() => document.createElement('canvas'), false),
    offscreen_gpu: run(() => new OffscreenCanvas(1, 1), false),
    html_cpu: run(() => document.createElement('canvas'), true),
    offscreen_cpu: run(() => new OffscreenCanvas(1, 1), true),
  });
})()
""")
    # Default canvases render on the Metal GPU surface; willReadFrequently keeps
    # the CPU raster path that matches Chrome's CPU canvas exactly.
    assert out["html_gpu"] == "ba5fc201"
    assert out["offscreen_gpu"] == "ba5fc201"
    assert out["html_cpu"] == "f1852b48"
    assert out["offscreen_cpu"] == "f1852b48"
