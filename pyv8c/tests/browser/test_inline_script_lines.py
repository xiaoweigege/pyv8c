"""Inline script stack lines are document lines, as Chrome reports them."""
import json
import re

import pytest

from pyv8c.async_api import Browser

HTML = """<!doctype html>
<html><head>
<script>
window.__lines = {};
try { throw new Error('first'); } catch (e) { window.__lines.first = e.stack; }
</script>
<script>
window.__lines.duplicateA = new Error('duplicate-a').stack;
</script>
<script>
window.__lines.duplicateB = new Error('duplicate-b').stack;
</script>
</head><body>
<script src="/ext.js"></script>
<script>
var s = document.createElement('script');
s.textContent = "window.__lines.dynamic = new Error('dynamic').stack;";
document.head.appendChild(s);
</script>
</body></html>"""

EXTERNAL = "\n\nwindow.__lines.external = new Error('external').stack;\n"


def line_number(stack, path=r""):
    match = re.search(r"http://line\.test/" + path + r":(\d+):\d+", stack)
    assert match, stack
    return int(match.group(1))


def document_line(marker):
    return next(number for number, line in enumerate(HTML.splitlines(), 1) if marker in line)


async def test_inline_script_stack_lines_follow_document_position():
    pytest.importorskip("pyv8c.pyv8", reason="native pyv8 extension is not importable")

    def loader(url, request):
        body = EXTERNAL if str(url).endswith("/ext.js") else HTML
        content_type = "text/javascript" if str(url).endswith("/ext.js") else "text/html"
        return {"status": 200, "url": str(url), "body": body,
                "headers": {"content-type": content_type}}

    browser = (await Browser(stub_logging="off", resource_loader=loader).__aenter__())
    try:
        page = browser.new_profile().new_page()
        await page.goto("http://line.test/", wait_until="load")
        stacks = json.loads(page.evaluate("JSON.stringify(window.__lines)"))
    finally:
        await browser.close()

    assert line_number(stacks["first"]) == document_line("throw new Error('first')")
    assert line_number(stacks["duplicateA"]) == document_line("duplicate-a")
    assert line_number(stacks["duplicateB"]) == document_line("duplicate-b")
    assert line_number(stacks["external"], r"ext\.js") == 3
    assert line_number(stacks["dynamic"]) == 1
