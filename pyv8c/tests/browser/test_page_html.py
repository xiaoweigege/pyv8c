"""``page.html()`` returns an offline snapshot; ``raw=True`` matches the browser."""

import pytest

from pyv8c.async_api import Browser
from pyv8c.foundation.host_errors import HostStateError
from pyv8c.sync_api import Browser as SyncBrowser


async def test_raw_html_serializes_the_live_document_with_doctype_and_attributes(page):
    await page.set_content(
        '<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01//EN" '
        '"http://www.w3.org/TR/html4/strict.dtd"><!--before-->'
        '<html lang="en"><head><title>x</title></head><body>'
        '<p a="1&amp;2">A &amp; B &lt;x&gt;</p><script>window.x=1;</script>'
        '<iframe srcdoc="<b>child</b>"></iframe></body></html><!--after-->')
    page.evaluate(
        "document.body.insertAdjacentHTML('beforeend', '<div id=\"dyn\">动态</div>')")
    assert page.html(raw=True) == (
        '<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01//EN" '
        '"http://www.w3.org/TR/html4/strict.dtd">'
        '<html lang="en"><head><title>x</title></head><body>'
        '<p a="1&amp;2">A &amp; B &lt;x&gt;</p><script>window.x=1;</script>'
        '<iframe srcdoc="&lt;b&gt;child&lt;/b&gt;"></iframe>'
        '<div id="dyn">动态</div></body></html>')


async def test_html_default_snapshot_removes_scripts_and_inserts_escaped_base(page):
    await page.set_content(
        '<!DOCTYPE html><html lang="en"><head>'
        '<base href="https://old.test/"><title>x</title>'
        '<script>window.old = 1;</script></head><body>'
        '<p id="r">before</p>'
        '<script>document.getElementById("r").textContent = "rendered"</script>'
        '<iframe srcdoc="<b>child</b>"></iframe></body></html>',
        url="https://example.test/a?x=1&y=2")
    assert page.html() == (
        '<!DOCTYPE html><html lang="en"><head>'
        '<base href="https://example.test/a?x=1&amp;y=2"><title>x</title></head>'
        '<body><p id="r">rendered</p>'
        '<iframe srcdoc="&lt;b&gt;child&lt;/b&gt;"></iframe></body></html>')
    raw = page.html(raw=True)
    assert '<base href="https://old.test/">' in raw
    assert raw.count('<script>') == 2
    assert 'textContent = "rendered"' in raw


async def test_html_snapshot_creates_a_head_when_the_document_has_none(page):
    await page.set_content(
        "<!DOCTYPE html><html><body><p>x</p></body></html>",
        url="https://example.test/page")
    page.evaluate("document.head.remove()")
    assert page.html() == (
        '<!DOCTYPE html><html><head><base href="https://example.test/page"></head>'
        '<body><p>x</p></body></html>')


@pytest.mark.parametrize("markup, expected", [
    ("<html><head></head><body></body></html>",
     "<html><head></head><body></body></html>"),
    ("<!doctype HTML><p>x",
     "<!DOCTYPE html><html><head></head><body><p>x</p></body></html>"),
    ('<!DOCTYPE html SYSTEM "about:legacy-compat"><p>x',
     '<!DOCTYPE html SYSTEM "about:legacy-compat">'
     "<html><head></head><body><p>x</p></body></html>"),
    ('<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01//EN"><p>x',
     '<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01//EN">'
     "<html><head></head><body><p>x</p></body></html>"),
    ('<!DOCTYPE html PUBLIC "" "sys"><p>x',
     '<!DOCTYPE html SYSTEM "sys">'
     "<html><head></head><body><p>x</p></body></html>"),
    ('<!DOCTYPE html PUBLIC "pub" ""><p>x',
     '<!DOCTYPE html PUBLIC "pub">'
     "<html><head></head><body><p>x</p></body></html>"),
    ('<!DOCTYPE html PUBLIC "pub" "sys" extra><p>x',
     '<!DOCTYPE html PUBLIC "pub" "sys">'
     "<html><head></head><body><p>x</p></body></html>"),
    ("<!DOCTYPE><p>x",
     "<html><head></head><body><p>x</p></body></html>"),
])
async def test_raw_html_doctype_variants_match_browser_serialization(
        page, markup, expected):
    await page.set_content(markup)
    assert page.html(raw=True) == expected


async def test_html_keeps_frames_as_tags_and_includes_dynamic_changes(page):
    await page.set_content(
        "<body><iframe srcdoc='<b>child</b>'></iframe></body>",
        url="https://frames.test/", wait_until="load")
    page.evaluate(
        "document.body.firstElementChild.id = 'frame';"
        "document.body.insertAdjacentHTML('beforeend', '<p>added</p>')")
    markup = page.html()
    assert markup.startswith(
        '<html><head><base href="https://frames.test/"></head><body>')
    assert '<iframe srcdoc="&lt;b&gt;child&lt;/b&gt;" id="frame"></iframe>' in markup
    assert "<b>child</b>" not in markup
    assert markup.endswith("<p>added</p></body></html>")


async def test_html_works_on_a_threaded_page():
    async with Browser(real_network=False, stub_logging="off",
                       threaded_pages=True) as browser:
        page = browser.new_profile().new_page()
        await page.set_content(
            "<!DOCTYPE html><html><head><script>window.a = 1;</script></head>"
            "<body><div id='a'>1</div></body></html>",
            url="https://threaded.test/")
        page.evaluate("document.getElementById('a').textContent = '2'")
        assert page.html() == (
            "<!DOCTYPE html><html><head><base href=\"https://threaded.test/\"></head>"
            "<body><div id=\"a\">2</div></body></html>")
        assert "<script>window.a = 1;</script>" in page.html(raw=True)
        await page.close()


async def test_html_rejects_a_closed_page(page):
    await page.set_content("<body>bye</body>")
    await page.close()
    with pytest.raises(HostStateError, match="closed"):
        page.html()


def test_sync_api_html_returns_snapshot_and_raw_document():
    with SyncBrowser(real_network=False, stub_logging="off") as browser:
        page = browser.new_profile().new_page()
        page.set_content(
            "<!DOCTYPE html><html><head><script>window.a = 1;</script></head>"
            "<body><p id='x'>a</p></body></html>",
            url="https://sync.test/page")
        page.evaluate("document.getElementById('x').textContent = 'b'")
        assert page.html() == (
            "<!DOCTYPE html><html><head><base href=\"https://sync.test/page\"></head>"
            "<body><p id=\"x\">b</p></body></html>")
        assert page.html(raw=True) == (
            "<!DOCTYPE html><html><head><script>window.a = 1;</script></head>"
            "<body><p id=\"x\">b</p></body></html>")
