"""``windowFeatures`` reflection on links, areas and forms (Chrome 159)."""

from pyv8c.async_api import Browser
from pyv8c.engine.idl import idl_path


async def test_window_features_reflects_the_content_attribute():
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment={"timezone": "UTC"},
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="https://example.test/",
                                wait_until="commit"))
        result = page.evaluate("""(() => {
            const anchor = document.createElement('a');
            const area = document.createElement('area');
            const form = document.createElement('form');
            const initial = [anchor.windowFeatures, area.windowFeatures, form.windowFeatures];
            anchor.windowFeatures = 'popup=1,width=200';
            area.setAttribute('windowfeatures', 'noopener');
            form.windowFeatures = 'height=300';
            return [initial,
                    anchor.getAttribute('windowfeatures'),
                    area.windowFeatures,
                    form.getAttribute('windowfeatures'),
                    'windowFeatures' in HTMLAnchorElement.prototype,
                    'windowFeatures' in HTMLAreaElement.prototype,
                    'windowFeatures' in HTMLFormElement.prototype];
        })()""")
        assert result == [
            ["", "", ""],
            "popup=1,width=200",
            "noopener",
            "height=300",
            True, True, True,
        ]
        assert page.evaluate("""(() => {
            const a = document.createElement('a');
            a.windowFeatures = null;
            return a.getAttribute('windowfeatures');
        })()""") == "null"
    finally:
        (await browser.close())
