from pyv8c.async_api import Browser
from pyv8c.platform.module_source import parse_module
from pyv8c.web.fetch.response import Response


async def test_static_module_imports_execute_dependency_before_entry_and_block_dcl():
    deferred = []

    def loader(url, request):
        if url.endswith("/dep.js"):
            return Response("window.__order.push('dep'); const answer = 41;", {"url": url, "content-type": "text/javascript"})
        if url.endswith("/main.js"):
            # Sampled when the module graph is fetched: nothing has executed
            # yet, because module execution is deferred until after parsing.
            deferred.append(page.evaluate("__order"))
            return Response("import { answer as value } from './dep.js'; window.__order.push('main:' + value);", {"url": url, "content-type": "text/javascript"})
        return Response("", {"url": url})

    browser = (await Browser(resource_loader=loader).__aenter__())
    page = browser.new_profile().new_page()
    page.evaluate("window.__order=[]; window.addEventListener('DOMContentLoaded', () => __order.push('dcl'))")
    (await page.set_content("<body><script type='module' src='/main.js'></script><div id='after'></div></body>", url="http://example.test/", wait_until="commit"))
    # Module fetch/execution is deferred; parsing itself continues.
    assert page.evaluate("document.querySelector('#after') !== null")
    assert deferred == [[]]
    (await page.run_until_idle())
    assert page.evaluate("__order") == ["dep", "main:41", "dcl"]
    (await browser.close())


def _script(source):
    return Response(source, {"content-type": "text/javascript"})


async def _open(files, html):
    def loader(url, request):
        for suffix, source in files.items():
            if url.endswith(suffix):
                response = _script(source)
                response.url = url
                return response
        response = _script("")
        response.url = url
        return response

    browser = (await Browser(resource_loader=loader).__aenter__())
    page = browser.new_profile().new_page()
    (await page.set_content(html, url="http://example.test/", wait_until="commit"))
    (await page.run_until_idle())
    return browser, page


async def _read(files, html, expression):
    browser, page = await _open(files, html)
    try:
        return page.evaluate(expression)
    finally:
        (await browser.close())


async def test_unspaced_import_reads_global_lexical_fallback():
    value = await _read(
        {
            "/dep.js": "window.__order.push('dep'); const answer = 41;",
            "/main.js": "import{answer as value}from'./dep.js'; window.__order.push('main:' + value);",
        },
        "<script>window.__order=[]; window.addEventListener('DOMContentLoaded', () => __order.push('dcl'))</script>"
        "<script type=module src=/main.js></script>",
        "__order",
    )
    assert value == ["dep", "main:41", "dcl"]


def test_import_meta_url_skips_identifier_and_member_tails():
    body = parse_module(
        "import.meta.urlFoo; import.meta.url.length; import.meta.url;",
        "http://example.test/m.js",
    ).body
    assert "import.meta.urlFoo" in body
    assert "import.meta.url.length" in body
    assert body.count('"http://example.test/m.js"') == 1


async def test_import_meta_url_replaces_only_the_exact_property():
    meta, text, template, interpolated = await _read(
        {
            "/meta.js": (
                "window.__meta = import.meta.url;"
                "window.__text = 'import.meta.url';"
                "window.__template = `import.meta.url`;"
                "window.__interpolated = `${import.meta.url}`;"
            ),
        },
        "<script type=module src=/meta.js></script>",
        "[__meta, __text, __template, __interpolated]",
    )
    assert meta == "http://example.test/meta.js"
    assert text == "import.meta.url"
    assert template == "import.meta.url"
    assert interpolated == "http://example.test/meta.js"


async def test_aliased_exports_do_not_share_one_global_binding():
    pair = await _read(
        {
            "/one.js": "const local = 1; export { local as a };",
            "/two.js": "const local = 2; export { local as a };",
            "/main.js": (
                "import { a as first } from './one.js';"
                "import { a as second } from './two.js';"
                "window.__pair = [first, second];"
            ),
        },
        "<script type=module src=/main.js></script>",
        "__pair",
    )
    assert pair == [1, 2]


async def test_export_alias_stays_distinct_from_a_local_function():
    imported, local = await _read(
        {
            "/bhk.js": "const axios = 3; export { axios as a }; function a(){ return 7; } window.__local = a();",
            "/main.js": "import { a } from './bhk.js'; window.__imported = a;",
        },
        "<script type=module src=/main.js></script>",
        "[__imported, __local]",
    )
    assert imported == 3
    assert local == 7


async def test_self_import_does_not_loop_and_later_import_sees_the_export():
    seen_undefined, later = await _read(
        {
            "/self.js": "import { value as seen } from './self.js'; export const value = 9; window.__seen = seen;",
            "/later.js": "import { value } from './self.js'; window.__later = value;",
        },
        "<script type=module src=/later.js></script>",
        "[__seen === undefined, __later]",
    )
    assert seen_undefined is True
    assert later == 9


def test_function_exports_render_before_dependency_callback():
    parsed = parse_module(
        "import './use.js';\n"
        "function b(x){return x+1}\n"
        "function* gen(){yield 1}\n"
        "function helper(x){return b(x)}\n"
        "export { helper as g, gen };\n"
        "export const value = 9;\n"
        "export class Box {}\n"
        "if(true){ function hidden(){return 1} }\n"
        "export default function(x){return x}\n",
        "http://example.test/lib.js",
    )
    assert parsed.hoisted_functions == ["b", "gen", "helper", "__pyv8_default"]
    rendered = parsed.render({"./use.js": "http://example.test/use.js"})
    strict, tail = rendered.split("'use strict';", 1)
    assert "__pyv8_run_module_deps" not in strict
    before, after = tail.split("__pyv8_run_module_deps();", 1)
    assert before.count('__pyv8_exports,"g"') == 1
    assert before.count('__pyv8_exports,"gen"') == 1
    assert before.count('__pyv8_exports,"default"') == 1
    assert '__pyv8_exports,"value"' not in before
    assert '__pyv8_exports,"Box"' not in before
    assert "function helper" not in before
    assert after.count('__pyv8_exports,"g"') == 0
    assert after.index("function helper") < after.index('__pyv8_exports,"value"')
    assert after.index("class Box") < after.index('__pyv8_exports,"Box"')


async def test_cycle_calls_exported_function_before_the_other_body():
    value = await _read(
        {
            "/lib.js": (
                "import './use.js';"
                "function b(x){return x+1}"
                "function helper(x){return b(x)}"
                "export { helper as g };"
            ),
            "/use.js": (
                "import { g as d } from './lib.js';"
                "window.__out = d(41);"
            ),
        },
        "<script type=module src=/lib.js></script>",
        "__out",
    )
    assert value == 42


async def test_exported_function_reads_a_const_initialized_in_the_body():
    value = await _read(
        {
            "/scale.js": "const factor = 2; export function scale(x){return x * factor}",
            "/main.js": "import { scale } from './scale.js'; window.__out = scale(3);",
        },
        "<script type=module src=/main.js></script>",
        "__out",
    )
    assert value == 6


async def test_dynamic_import_returns_namespace_exports():
    value = await _read(
        {"/mod.js": "export const value = 9;"},
        "<script>window.__box = 'pending'; import('/mod.js').then(ns => { window.__box = ns.value; }, err => { window.__box = 'err:' + err; });</script>",
        "__box",
    )
    assert value == 9
