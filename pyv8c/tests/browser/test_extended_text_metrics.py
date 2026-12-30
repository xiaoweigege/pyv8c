"""Canvas ExtendedTextMetrics: ShapedText, GlyphRun, TextMetrics and clusters."""

import json

from pyv8c.async_api import Browser
from pyv8c.engine.idl import idl_path
from pyv8c.foundation.environment import BrowserEnvironment, profile_path


async def _page():
    environment = BrowserEnvironment.from_file(profile_path("darwin"))
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment=environment,
    ).__aenter__())
    page = browser.new_profile().new_page()
    (await page.set_content("<body></body>", url="https://example.test/",
                            wait_until="commit"))
    return browser, page


async def test_shaped_text_metrics_and_clusters():
    browser, page = await _page()
    try:
        out = json.loads(page.evaluate("""JSON.stringify((() => {
            const canvas = document.createElement('canvas');
            canvas.width = 200; canvas.height = 60;
            const ctx = canvas.getContext('2d');
            ctx.font = '20px Arial';
            const methods = ['shapeText', 'fillGlyphRun', 'strokeGlyphRun',
                'fillGlyphRuns', 'strokeGlyphRuns', 'fillTextCluster',
                'strokeTextCluster'];
            const shaped = ctx.shapeText('Hello');
            const runs = shaped.glyphRuns();
            const run = runs[0];
            const metrics = ctx.measureText('Hello');
            const clusters = metrics.getTextClusters();
            const opts = metrics.getTextClusters({align: 'right', baseline: 'top'});
            const sub = metrics.getTextClusters(1, 3, {align: 'center'});
            const empty = ctx.measureText('').getTextClusters();
            const rect = metrics.getActualBoundingBox(0, 5);
            const selection = metrics.getSelectionRects(0, 5);
            const pos = shaped.positionToAdvance(2);
            return {
                methods: methods.map(name => typeof ctx[name]),
                offscreenMethods: methods.map(name =>
                    typeof OffscreenCanvasRenderingContext2D.prototype[name]),
                runCount: runs.length,
                run: [run.start, run.end, typeof run.x, typeof run.y,
                      typeof run.width, typeof run.textMetrics().width],
                runMetricsWidth: run.textMetrics().width > 0,
                em: [metrics.emHeightAscent > 0, metrics.emHeightDescent > 0],
                clusters: clusters.map(c =>
                    [c.start, c.end, c.align, c.baseline, typeof c.x, typeof c.y]),
                opts: opts.map(c => [c.align, c.baseline]),
                sub: sub.map(c => [c.start, c.end, c.align, c.baseline]),
                empty,
                rect: [rect.x, rect.y, rect.width, rect.height],
                selection: selection.map(r => [r.x, r.y, r.width, r.height]),
                index: metrics.getIndexFromOffset(10),
                roundTrip: shaped.advanceToPosition(pos),
                pos,
                clustersIdentity: metrics.getTextClusters().length === clusters.length,
            };
        })())"""))
        assert out["methods"] == ["function"] * 7
        assert out["offscreenMethods"] == ["function"] * 7
        assert out["runCount"] == 1
        assert out["run"][:2] == [0, 5]
        assert out["run"][2:] == ["number", "number", "number", "number"]
        assert out["runMetricsWidth"] is True
        assert out["em"] == [True, True]
        assert len(out["clusters"]) > 0
        for start, end, align, baseline, xt, yt in out["clusters"]:
            assert 0 <= start < end <= 5
            assert (align, baseline) == ("left", "alphabetic")
            assert (xt, yt) == ("number", "number")
        assert all(pair == ["right", "top"] for pair in out["opts"])
        assert all(item[2:] == ["center", "alphabetic"] for item in out["sub"])
        assert all(item[0] >= 1 and item[1] <= 3 for item in out["sub"])
        assert out["empty"] == []
        assert out["rect"][2] > 0 and out["rect"][3] > 0
        assert len(out["selection"]) >= 1
        assert out["selection"][0][2] > 0 and out["selection"][0][3] > 0
        assert isinstance(out["index"], int)
        assert isinstance(out["pos"], (int, float))
        assert isinstance(out["roundTrip"], (int, float))
    finally:
        (await browser.close())


async def test_extended_text_metric_errors():
    browser, page = await _page()
    try:
        result = page.evaluate("""(() => {
            const ctx = document.createElement('canvas').getContext('2d');
            ctx.font = '16px Arial';
            const m = ctx.measureText('Hi!');
            const st = ctx.shapeText('Hi!');
            const out = {};
            const run = (name, fn) => {
                try { out[name] = fn(); }
                catch (e) { out[name] = [e.name, e.message]; }
            };
            run('clusters_bad_range', () => m.getTextClusters(3, 3));
            run('clusters_bad_end', () => m.getTextClusters(0, 4));
            run('clusters_bad_enum', () => m.getTextClusters({align: 'bogus'}));
            run('clusters_bad_baseline', () => m.getTextClusters({baseline: 'bogus'}));
            run('clusters_num1', () => m.getTextClusters(1));
            run('clusters_empty_range', () => ctx.measureText('').getTextClusters(0, 0));
            run('m_adv_nan', () => m.getIndexFromOffset(NaN));
            run('m_rects_bad', () => m.getSelectionRects(0, 4));
            run('m_box_bad', () => m.getActualBoundingBox(3, 3));
            run('st_adv_nan', () => st.advanceToPosition(NaN));
            run('st_pos_bad', () => st.positionToAdvance(4));
            run('st_rects_bad', () => st.selectionRects(0, 4));
            run('fill_cl_bad', () => ctx.fillTextCluster({}, 0, 0));
            run('shape_missing', () => ctx.shapeText());
            return out;
        })()""")
        assert result["clusters_bad_range"] == [
            "IndexSizeError",
            "Failed to execute 'getTextClusters' on 'TextMetrics': "
            "The start provided (3) is greater than or equal to the maximum bound (3)."]
        assert result["clusters_bad_end"] == [
            "IndexSizeError",
            "Failed to execute 'getTextClusters' on 'TextMetrics': "
            "The end provided (4) is greater than the maximum bound (3)."]
        assert result["clusters_bad_enum"] == [
            "TypeError",
            "Failed to execute 'getTextClusters' on 'TextMetrics': Failed to read "
            "the 'align' property from 'TextClusterOptions': The provided value "
            "'bogus' is not a valid enum value of type CanvasTextAlign."]
        assert result["clusters_bad_baseline"] == [
            "TypeError",
            "Failed to execute 'getTextClusters' on 'TextMetrics': Failed to read "
            "the 'baseline' property from 'TextClusterOptions': The provided value "
            "'bogus' is not a valid enum value of type CanvasTextBaseline."]
        assert result["clusters_num1"] == [
            "TypeError",
            "Failed to execute 'getTextClusters' on 'TextMetrics': "
            "The provided value is not of type 'TextClusterOptions'."]
        assert result["clusters_empty_range"][0] == "IndexSizeError"
        assert result["m_adv_nan"] == [
            "TypeError",
            "Failed to execute 'getIndexFromOffset' on 'TextMetrics': "
            "The provided double value is non-finite."]
        assert result["m_rects_bad"][0] == "IndexSizeError"
        assert result["m_box_bad"][0] == "IndexSizeError"
        assert result["st_adv_nan"] == [
            "TypeError",
            "Failed to execute 'advanceToPosition' on 'ShapedText': "
            "The provided double value is non-finite."]
        assert result["st_pos_bad"] == [
            "IndexSizeError",
            "Failed to execute 'positionToAdvance' on 'ShapedText': "
            "The position provided (4) is greater than the maximum bound (3)."]
        assert result["st_rects_bad"] == [
            "IndexSizeError",
            "Failed to execute 'selectionRects' on 'ShapedText': "
            "The end provided (4) is greater than the maximum bound (3)."]
        assert result["fill_cl_bad"] == [
            "TypeError",
            "Failed to execute 'fillTextCluster' on 'CanvasRenderingContext2D': "
            "parameter 1 is not of type 'TextCluster'."]
        assert result["shape_missing"][0] == "TypeError"
    finally:
        (await browser.close())


async def test_glyph_run_and_cluster_drawing_matches_text_drawing():
    browser, page = await _page()
    try:
        out = json.loads(page.evaluate("""JSON.stringify((() => {
            const make = () => {
                const c = document.createElement('canvas');
                c.width = 160; c.height = 60;
                const x = c.getContext('2d');
                x.font = '20px Arial'; x.fillStyle = '#000';
                return x;
            };
            const stats = (x) => {
                const d = x.getImageData(0, 0, 160, 60).data;
                let n = 0, minX = 999, minY = 999, maxX = -1, maxY = -1;
                for (let i = 3, p = 0; i < d.length; i += 4, p++) {
                    if (!d[i]) continue;
                    n++;
                    const px = p % 160, py = (p / 160) | 0;
                    if (px < minX) minX = px;
                    if (px > maxX) maxX = px;
                    if (py < minY) minY = py;
                    if (py > maxY) maxY = py;
                }
                return [n, minX, minY, maxX, maxY];
            };
            const x = make();
            const shaped = x.shapeText('Hello');
            const run = shaped.glyphRuns()[0];
            x.fillText('Hello', 10, 30);
            const text = stats(x);
            x.clearRect(0, 0, 160, 60); x.fillGlyphRun(run, 10, 30);
            const glyph = stats(x);
            x.clearRect(0, 0, 160, 60); x.fillGlyphRuns(shaped.glyphRuns(), 10, 30);
            const glyphs = stats(x);
            x.clearRect(0, 0, 160, 60); x.strokeText('Hello', 10, 30);
            const strokeText = stats(x);
            x.clearRect(0, 0, 160, 60); x.strokeGlyphRun(run, 10, 30);
            const strokeGlyph = stats(x);
            x.clearRect(0, 0, 160, 60); x.strokeGlyphRuns(shaped.glyphRuns(), 10, 30);
            const strokeGlyphs = stats(x);
            const cluster = x.measureText('Hi').getTextClusters()[0];
            x.clearRect(0, 0, 160, 60); x.fillTextCluster(cluster, 10, 30);
            const clusterFill = stats(x);
            x.clearRect(0, 0, 160, 60); x.strokeTextCluster(cluster, 10, 30);
            const clusterStroke = stats(x);
            const off = new OffscreenCanvas(80, 40).getContext('2d');
            off.font = '20px Arial'; off.fillStyle = '#000';
            const offShaped = off.shapeText('Off');
            off.fillGlyphRun(offShaped.glyphRuns()[0], 10, 25);
            const data = off.getImageData(0, 0, 80, 40).data;
            let offPixels = 0;
            for (let i = 3; i < data.length; i += 4) if (data[i]) offPixels++;
            return {text, glyph, glyphs, strokeText, strokeGlyph, strokeGlyphs,
                    clusterFill, clusterStroke, offPixels};
        })())"""))
        assert out["glyph"] == out["text"]
        assert out["glyphs"] == out["text"]
        assert out["text"][0] > 0
        assert out["strokeGlyph"] == out["strokeText"]
        assert out["strokeGlyphs"] == out["strokeText"]
        assert out["strokeText"][0] > 0
        assert out["clusterFill"][0] > 0
        assert out["clusterStroke"][0] > 0
        assert out["offPixels"] > 0
    finally:
        (await browser.close())
