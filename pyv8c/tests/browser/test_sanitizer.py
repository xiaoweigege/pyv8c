"""``Sanitizer`` configuration surface and Chrome 159 mutators."""

import json

from pyv8c.async_api import Browser
from pyv8c.engine.idl import idl_path


async def test_sanitizer_get_and_validation():
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment={"timezone": "UTC"},
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="https://example.test/",
                                wait_until="commit"))
        result = json.loads(page.evaluate("""JSON.stringify((() => {
            const out = {};
            try {
                const s = new Sanitizer({elements: ['p'], attributes: ['id'],
                    dataAttributes: false, comments: false});
                const cfg = s.get();
                out.first = [cfg.elements, cfg.attributes, cfg.dataAttributes,
                             cfg.comments, cfg.javascriptURLs];
            } catch (e) { out.first = [e.name, e.message]; }
            out.mask = null;
            try {
                const s2 = new Sanitizer({removeElements: ['p'],
                    replaceWithChildrenElements: ['p']});
                out.mask = ['ok', s2.get()];
            } catch (e) { out.mask = [e.name, e.message]; }
            return out;
        })())"""))
        assert result["first"][0] == [{
            "name": "p",
            "namespace": "http://www.w3.org/1999/xhtml",
            "removeAttributes": [],
        }]
        assert result["first"][1] == [{"name": "id", "namespace": None}]
        assert result["first"][2:] == [False, False, True]
        assert result["mask"] == [
            "TypeError",
            "Failed to construct 'Sanitizer': Invalid Sanitizer configuration.",
        ]
    finally:
        (await browser.close())


async def test_sanitizer_javascript_urls_and_remove_unsafe():
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment={"timezone": "UTC"},
    ).__aenter__())
    try:
        page = browser.new_profile().new_page()
        (await page.set_content("<body></body>", url="https://example.test/",
                                wait_until="commit"))
        result = json.loads(page.evaluate("""JSON.stringify((() => {
            const s = new Sanitizer();
            const j1 = s.setJavascriptURLs(false);
            const before = s.get().javascriptURLs;
            const j3 = s.setJavascriptURLs(true);
            const after = s.get().javascriptURLs;
            const u = new Sanitizer({elements: ['script', 'p'],
                attributes: ['onclick', 'id']});
            const u1 = u.removeUnsafe();
            const u2 = u.removeUnsafe();
            return [j1, before, j3, after, u1, u2, u.get()];
        })())"""))
        assert result[:6] == [False, False, True, True, True, False]
        config = result[6]
        assert config["elements"] == [{
            "name": "p",
            "namespace": "http://www.w3.org/1999/xhtml",
            "removeAttributes": [],
        }]
        assert config["attributes"] == [{"name": "id", "namespace": None}]
        assert config["javascriptURLs"] is False
        assert config["comments"] is True
        assert config["dataAttributes"] is True
    finally:
        (await browser.close())
