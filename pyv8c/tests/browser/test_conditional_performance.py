"""Conditional performance entry interfaces carry their registering window (Chrome 159)."""

from pyv8c import pyv8
from pyv8c.async_api import Browser
from pyv8c.engine.idl import idl_path
from pyv8c.web.bom.performance import (
    PerformanceMarkConditional,
    PerformanceMeasureConditional,
)


async def test_conditional_performance_window_attribute():
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment={"timezone": "UTC"},
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="https://example.test/",
                                wait_until="commit"))
        assert page.evaluate("""(() => [
            typeof PerformanceMarkConditional,
            typeof PerformanceMeasureConditional,
            'window' in PerformanceMarkConditional.prototype,
            'window' in PerformanceMeasureConditional.prototype,
        ])()""") == ["function", "function", True, True]
        mark = PerformanceMarkConditional("m", 1.0, window=page.window)
        measure = PerformanceMeasureConditional("x", 1.0, 5.0, window=page.window)
        assert mark.get_name() == "m"
        assert mark.get_entryType() == "mark-conditional"
        assert mark.get_window() is page.window
        assert measure.get_entryType() == "measure-conditional"
        assert measure.get_duration() == 5.0
        assert measure.get_window() is page.window
        assert PerformanceMarkConditional("m").get_window() is pyv8.Null
    finally:
        (await browser.close())
