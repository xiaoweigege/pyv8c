"""WebMCP: ModelContext tools, execution, events, invocations and continuations."""

import asyncio
import json

import pytest

from pyv8c.async_api import Browser
from pyv8c.engine.idl import idl_path
from pyv8c.web.dom.model_context import complete_tool_resumption


@pytest.fixture(scope="module")
async def webmcp_browser():
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment={"timezone": "UTC"},
    ).__aenter__())
    try:
        yield browser
    finally:
        (await browser.close())


async def _new_page(browser, url="https://example.test/"):
    page = browser.new_profile().new_page()
    (await page.set_content("<body></body>", url=url, wait_until="commit"))
    return page


async def _run_async(page, source):
    page.evaluate(
        "window.__out = null; window.__err = null; window.__done = false;"
        "(async () => { try {"
        "  const value = await (" + source + ");"
        "  window.__out = JSON.stringify(value);"
        "} catch (e) { window.__err = String(e && e.stack || e); }"
        "finally { window.__done = true; } })()")
    for _ in range(100):
        (await page.run_until_idle(timeout=5))
        if page.evaluate("window.__done") is True:
            break
        await asyncio.sleep(0.01)
    assert page.evaluate("window.__done") is True
    assert page.evaluate("window.__err === null") is True, page.evaluate("window.__err")
    raw = page.evaluate("window.__out === undefined ? null : window.__out")
    return None if raw is None else json.loads(raw)


async def test_registration_validation_snapshot_and_visibility(webmcp_browser):
    page = await _new_page(webmcp_browser)
    try:
        out = await _run_async(page, r"""(async () => {
            const out = {};
            const run = async (name, fn) => {
                try { out[name] = JSON.parse(JSON.stringify(await fn())); }
                catch (e) { out[name] = {error: e.name, message: e.message}; }
            };
            const mc = document.modelContext;
            out.same = mc === document.modelContext;
            out.types = [typeof ModelContext, typeof Tool,
                typeof ModelContextToolInvocation, typeof ToolActivatedEvent,
                typeof ToolCancelEvent, typeof document.modelContext];
            out.protos = {
                mc: Object.getOwnPropertyNames(ModelContext.prototype),
                tool: Object.getOwnPropertyNames(Tool.prototype),
                inv: Object.getOwnPropertyNames(ModelContextToolInvocation.prototype),
            };
            const changes = [];
            mc.addEventListener('toolchange', e =>
                changes.push([e.type, e.isTrusted, e.bubbles]));
            const tool = {name: 'b-tool', description: 'desc',
                inputSchema: {type: 'object'},
                execute: async (input, opts) => ({
                    echo: input.a, n: 1,
                    keys: Object.keys(opts),
                    inv: opts.invocation instanceof ModelContextToolInvocation,
                })};
            await run('register', async () => { await mc.registerTool(tool); return 'ok'; });
            await run('register_title', async () => {
                await mc.registerTool({name: 'a_tool', description: 'd2',
                    title: 'My Title', annotations: {readOnlyHint: true},
                    execute: () => 'plain'});
                return 'ok';
            });
            out.changes_after_register = changes.slice();
            await run('dup', () => mc.registerTool(tool));
            await run('bad_name', () => mc.registerTool(
                {name: 'bad name', description: 'd', execute: () => 1}));
            await run('empty_name', () => mc.registerTool(
                {name: '', description: 'd', execute: () => 1}));
            await run('long_name', () => mc.registerTool(
                {name: 'a'.repeat(129), description: 'd', execute: () => 1}));
            await run('empty_desc', () => mc.registerTool(
                {name: 'x1', description: '', execute: () => 1}));
            await run('schema_undefined', () => mc.registerTool(
                {name: 'x2', description: 'd',
                 inputSchema: {toJSON() { return undefined; }}, execute: () => 1}));
            await run('schema_throw', () => mc.registerTool(
                {name: 'x3', description: 'd',
                 inputSchema: {toJSON() { throw new RangeError('boom'); }},
                 execute: () => 1}));
            await run('missing_name', () => mc.registerTool(
                {description: 'd', execute: () => 1}));
            await run('missing_exec', () => mc.registerTool(
                {name: 'x4', description: 'd'}));
            await run('null_tool', () => mc.registerTool(null));
            await run('noarg', () => mc.registerTool());
            await run('bad_schema_type', () => mc.registerTool(
                {name: 'x5', description: 'd', inputSchema: 5, execute: () => 1}));
            await run('insecure_exposed', () => mc.registerTool(
                {name: 'x6', description: 'd', execute: () => 1},
                {exposedTo: ['http://example.com']}));
            await run('secure_exposed', async () => {
                await mc.registerTool({name: 'x7', description: 'd',
                    execute: () => 1}, {exposedTo: ['https://example.com']});
                return 'ok';
            });
            await run('aborted_register', () => {
                const c = new AbortController(); c.abort('why');
                return mc.registerTool({name: 'x8', description: 'd',
                    execute: () => 1}, {signal: c.signal});
            });
            await run('later_abort', async () => {
                const c = new AbortController();
                await mc.registerTool({name: 'x9', description: 'd',
                    execute: () => 1}, {signal: c.signal});
                c.abort(new RangeError('gone'));
                return 'aborted';
            });
            await run('tools', async () => {
                const tools = await mc.getTools();
                return tools.map(t => [t.name, t.title, t.description, t.origin,
                    t.window === window, t.inputSchema, t.outputSchema,
                    t.annotations, t.inputSchema === t.inputSchema,
                    t.annotations === t.annotations]);
            });
            await run('tools_bad_origin', () => mc.getTools(
                {fromOrigins: ['http://example.com']}));
            await run('tools_good_origin', async () =>
                (await mc.getTools({fromOrigins: ['https://example.com']}))
                    .map(t => t.name));
            out.changes = changes;
            out.all_names = (await mc.getTools()).map(t => t.name);
            return out;
        })()""")
        assert out["same"] is True
        assert out["types"] == ["function", "function", "function", "function",
                                "function", "object"]
        assert out["protos"]["mc"] == [
            "ontoolchange", "ontoolactivated", "ontoolcancel", "executeTool",
            "getTools", "registerTool", "resumeTool", "waitForToolsUntil",
            "constructor"]
        assert out["protos"]["tool"] == [
            "name", "description", "title", "window", "origin", "inputSchema",
            "outputSchema", "annotations", "constructor"]
        assert out["protos"]["inv"] == ["requestToken", "constructor"]
        assert out["register"] == "ok"
        assert out["register_title"] == "ok"
        assert out["changes_after_register"] == [
            ["toolchange", True, False], ["toolchange", True, False]]
        assert out["dup"] == {"error": "InvalidStateError", "message": "Duplicate tool name"}
        assert out["bad_name"] == {"error": "InvalidStateError", "message": "Invalid tool name"}
        assert out["empty_name"] == {"error": "InvalidStateError", "message": "Invalid tool name"}
        assert out["long_name"] == {"error": "InvalidStateError", "message": "Invalid tool name"}
        assert out["empty_desc"] == {"error": "InvalidStateError",
                                     "message": "Description is required"}
        assert out["schema_undefined"] == {
            "error": "TypeError",
            "message": "Failed to execute 'registerTool' on 'ModelContext': "
                       "invalid input schema: toJSON() returns undefined"}
        assert out["schema_throw"] == {"error": "RangeError", "message": "boom"}
        assert out["missing_name"]["error"] == "TypeError"
        assert out["missing_name"]["message"].endswith(
            "Failed to read the 'name' property from 'ModelContextTool': "
            "Required member is undefined.")
        assert out["missing_exec"]["message"].endswith(
            "Failed to read the 'execute' property from 'ModelContextTool': "
            "Required member is undefined.")
        assert out["null_tool"] == {
            "error": "TypeError",
            "message": "Failed to execute 'registerTool' on 'ModelContext': "
                       "The provided value is not of type 'ModelContextTool'."}
        assert out["noarg"] == {
            "error": "TypeError",
            "message": "Failed to execute 'registerTool' on 'ModelContext': "
                       "1 argument required, but only 0 present."}
        assert out["bad_schema_type"]["message"].endswith(
            "Failed to read the 'inputSchema' property from 'ModelContextTool': "
            "Failed to convert value to 'object'.")
        assert out["insecure_exposed"] == {
            "error": "SecurityError",
            "message": "Only secure origins are allowed in the exposedTo list."}
        assert out["secure_exposed"] == "ok"
        assert out["aborted_register"] == {}
        assert out["later_abort"] == "aborted"
        tools = {item[0]: item for item in out["tools"]}
        assert list(tools) == ["a_tool", "b-tool", "x7"]
        assert tools["a_tool"][:4] == ["a_tool", "My Title", "d2",
                                       "https://example.test"]
        assert tools["a_tool"][4] is True
        assert tools["a_tool"][5] is None and tools["a_tool"][6] is None
        assert tools["a_tool"][7] == {
            "readOnlyHint": True, "untrustedContentHint": False,
            "consequentialHint": False, "debugging": False}
        assert tools["a_tool"][8:10] == [True, True]
        assert tools["b-tool"][1] == ""
        assert tools["b-tool"][5] == {"type": "object"}
        assert tools["b-tool"][6] is None and tools["b-tool"][7] is None
        assert out["tools_bad_origin"] == {
            "error": "SecurityError",
            "message": "Only secure origins are allowed in the fromOrigins list."}
        assert out["tools_good_origin"] == ["a_tool", "b-tool", "x7"]
        assert out["all_names"] == ["a_tool", "b-tool", "x7"]
        assert len(out["changes"]) >= 5
    finally:
        (await page.close())


async def test_execute_tool_results_errors_and_events(webmcp_browser):
    page = await _new_page(webmcp_browser)
    try:
        out = await _run_async(page, r"""(async () => {
            const mc = document.modelContext;
            const events = [];
            mc.addEventListener('toolactivated', e =>
                events.push([e.type, e.toolName, e.isTrusted,
                    e instanceof ToolActivatedEvent]));
            mc.addEventListener('toolcancel', e =>
                events.push([e.type, e.toolName, e.isTrusted,
                    e instanceof ToolCancelEvent]));
            const run = async (name, fn) => {
                try { out[name] = JSON.parse(JSON.stringify(await fn())); }
                catch (e) { out[name] = {error: e.name, message: e.message}; }
            };
            const out = {};
            let calls = [];
            await mc.registerTool({name: 'b-tool', description: 'desc',
                inputSchema: {type: 'object'},
                execute: async (input, opts) => {
                    calls.push([input, Object.keys(opts),
                        opts.signal instanceof AbortSignal,
                        opts.invocation instanceof ModelContextToolInvocation]);
                    return {echo: input.a, n: 1};
                }});
            await mc.registerTool({name: 'plain', description: 'd',
                execute: () => 'plain'});
            await mc.registerTool({name: 'rej', description: 'd',
                execute: async () => { throw new RangeError('x'); }});
            await mc.registerTool({name: 'rej_sync', description: 'd',
                execute: () => { throw new RangeError('sync'); }});
            await mc.registerTool({name: 'num', description: 'd',
                execute: () => 5});
            await mc.registerTool({name: 'undef', description: 'd',
                execute: () => undefined});
            await mc.registerTool({name: 'nullv', description: 'd',
                execute: () => null});
            await mc.registerTool({name: 'empty', description: 'd',
                execute: () => ''});
            await mc.registerTool({name: 'arr', description: 'd',
                execute: () => [1, 2]});
            await mc.registerTool({name: 'tojson', description: 'd',
                execute: () => ({toJSON() { throw new RangeError('jj'); }})});
            const get = async name => (await mc.getTools()).find(t => t.name === name);
            await run('execute', async () => [await mc.executeTool(
                await get('b-tool'), {a: 'hi'}), calls]);
            await run('plain', async () => mc.executeTool(await get('plain')));
            for (const name of ['rej', 'rej_sync', 'num', 'undef', 'nullv',
                                'empty', 'arr', 'tojson']) {
                await run(name, async () => mc.executeTool(await get(name), {}));
            }
            await run('undef_input', async () => {
                calls = [];
                const r = await mc.executeTool(await get('b-tool'), undefined);
                return [r, calls];
            });
            await run('primitive_input', async () => mc.executeTool(
                await get('b-tool'), {toJSON() { return 5; }}));
            await run('bad_tool', () => mc.executeTool({}, {}));
            await run('null_input', async () => mc.executeTool(
                await get('b-tool'), null));
            await run('nonobject_input', async () => mc.executeTool(
                await get('b-tool'), 5));
            let snapshot;
            {
                const c = new AbortController();
                await mc.registerTool({name: 'temp', description: 'd',
                    execute: () => 'ok'}, {signal: c.signal});
                snapshot = await get('temp');
                c.abort('gone');
            }
            await run('unregistered', () => mc.executeTool(snapshot, {}));
            const c = new AbortController(); c.abort('nope');
            await run('aborted', async () => mc.executeTool(
                await get('b-tool'), {}, {signal: c.signal}));
            out.events = events;
            return out;
        })()""")
        assert out["execute"][0] == "{\"echo\":\"hi\",\"n\":1}"
        assert out["execute"][1] == [[{"a": "hi"}, ["signal", "invocation"],
                                      True, True]]
        assert out["plain"] == "plain"
        assert out["rej"] == {"error": "OperationError",
                              "message": "Tool execution failed."}
        assert out["rej_sync"] == {"error": "OperationError",
                                   "message": "Tool execution failed."}
        assert out["num"] == "5"
        assert out["undef"] == "undefined"
        assert out["nullv"] == "null"
        assert out["empty"] == "Operation succeeded"
        assert out["arr"] == "[1,2]"
        assert out["tojson"] == {"error": "OperationError",
                                 "message": "Tool execution failed."}
        assert out["undef_input"] == ["{\"n\":1}", [[
            {}, ["signal", "invocation"], True, True]]]
        assert out["primitive_input"] == {
            "error": "DataError",
            "message": "Failed to parse tool input arguments."}
        assert out["bad_tool"] == {
            "error": "TypeError",
            "message": "Failed to execute 'executeTool' on 'ModelContext': "
                       "parameter 1 is not of type 'Tool'."}
        assert out["null_input"] == {
            "error": "TypeError",
            "message": "Failed to execute 'executeTool' on 'ModelContext': "
                       "parameter 2 is not of type 'object'."}
        assert out["nonobject_input"] == out["null_input"]
        assert out["unregistered"] == {
            "error": "NotFoundError",
            "message": "The requested tool was not found or is not accessible."}
        assert out["aborted"] == {}
        activated = [event for event in out["events"]
                     if event[0] == "toolactivated"]
        assert activated[0] == ["toolactivated", "b-tool", True, True]
        assert any(event[1] == "plain" for event in activated)
    finally:
        (await page.close())


async def test_external_signal_abort_dispatches_toolcancel(webmcp_browser):
    page = await _new_page(webmcp_browser)
    try:
        out = await _run_async(page, r"""(async () => {
            const mc = document.modelContext;
            const events = [];
            mc.addEventListener('toolactivated', e =>
                events.push(['activated', e.toolName, e.isTrusted]));
            mc.addEventListener('toolcancel', e =>
                events.push(['cancel', e.toolName, e.isTrusted]));
            let signal = null;
            await mc.registerTool({name: 'slow', description: 'd',
                execute: (input, opts) => {
                    signal = opts.signal;
                    return new Promise((resolve) => {
                        opts.signal.addEventListener('abort', () => {
                            window.__internalAborted = opts.signal.aborted;
                            resolve('late');
                        });
                        Promise.resolve().then(() =>
                            window.__ctrl.abort('cancel-reason'));
                    });
                }});
            const tool = (await mc.getTools()).find(t => t.name === 'slow');
            const ctrl = new AbortController();
            window.__ctrl = ctrl;
            let outcome = null;
            try {
                await mc.executeTool(tool, {}, {signal: ctrl.signal});
                outcome = ['ok'];
            } catch (e) {
                outcome = ['err', typeof e === 'string' ? e : e.name];
            }
            return {outcome, events, signalIsSignal: signal instanceof AbortSignal,
                    internalAborted: window.__internalAborted === true,
                    externalAborted: ctrl.signal.aborted};
        })()""")
        assert out["outcome"] == ["err", "cancel-reason"]
        assert out["events"] == [["activated", "slow", True],
                                 ["cancel", "slow", True]]
        assert out["signalIsSignal"] is True
        assert out["internalAborted"] is True
        assert out["externalAborted"] is True
    finally:
        (await page.close())


async def test_continuation_token_and_resume_lifecycle(webmcp_browser):
    page = await _new_page(webmcp_browser)
    try:
        out = await _run_async(page, r"""(async () => {
            const mc = document.modelContext;
            window.__mc = mc;
            let token = null;
            await mc.registerTool({name: 'cont', description: 'd',
                execute: async (input, opts) => {
                    token = await opts.invocation.requestToken();
                    window.__token = token;
                    let second = null;
                    try { await opts.invocation.requestToken(); }
                    catch (e) { second = [e.name, e.message]; }
                    return {first: input.a, second};
                }});
            const tool = (await mc.getTools()).find(t => t.name === 'cont');
            const result = await mc.executeTool(tool, {a: 1});
            window.__resumeResolved = false;
            mc.resumeTool(token, async (input, opts) => {
                let reqErr = null;
                try { await opts.invocation.requestToken(); }
                catch (e) { reqErr = [e.name, e.message]; }
                window.__resumed = {input, signalIs: opts.signal instanceof AbortSignal,
                    aborted: opts.signal.aborted, reqErr};
                return {ok: true};
            }).then(() => { window.__resumeResolved = true; },
                    () => { window.__resumeResolved = 'rejected'; });
            let duplicate = null;
            try { await mc.resumeTool(token, () => 1); }
            catch (e) { duplicate = [e.name, e.message]; }
            let badFormat = null;
            try { await mc.resumeTool('nope', () => 1); }
            catch (e) { badFormat = [e.name, e.message]; }
            let unknown = null;
            try {
                await mc.resumeTool('123e4567-e89b-42d3-a456-426614174000', () => 1);
            } catch (e) { unknown = [e.name, e.message]; }
            return {result, token, duplicate, badFormat, unknown};
        })()""")
        assert json.loads(out["result"]) == {
            "first": 1,
            "second": ["InvalidStateError",
                       "Cannot request more than one continuation token per tool invocation."],
        }
        assert len(out["token"]) == 36
        assert out["duplicate"] == [
            "InvalidAccessError", "Invalid or already redeemed continuation token."]
        assert out["badFormat"] == [
            "InvalidAccessError", "Invalid or already redeemed continuation token."]
        assert out["unknown"] == [
            "InvalidAccessError", "Continuation token could not be redeemed."]
        assert page.evaluate("window.__resumeResolved") is True
        token = page.evaluate("window.__token")
        assert complete_tool_resumption(page.document, token, '{"x": 2}') is True
        (await page.run_until_idle(timeout=5))
        resumed = json.loads(page.evaluate("JSON.stringify(window.__resumed)"))
        assert resumed == {
            "input": {"x": 2},
            "signalIs": True,
            "aborted": False,
            "reqErr": ["InvalidStateError",
                       "Cannot request a continuation token from a resumed tool continuation."],
        }
        assert complete_tool_resumption(page.document, token, '{"x": 3}') is False
        result = page.evaluate("""(() => {
            try { const mc = document.modelContext; mc.resumeTool(); return null; }
            catch (e) { return [e.name, e.message]; }
        })()""")
        assert result == [
            "TypeError",
            "Failed to execute 'resumeTool' on 'ModelContext': "
            "2 arguments required, but only 0 present."]
    finally:
        (await page.close())


async def test_wait_for_tools_until_and_provider_ready(webmcp_browser):
    page = await _new_page(webmcp_browser)

    class Provider:
        def __init__(self):
            self.ready = []

        def set_tools_ready(self, ready):
            self.ready.append(ready)

    provider = Provider()
    page.services.context_services.model_context_provider = provider
    try:
        out = page.evaluate("""(() => {
            const mc = document.modelContext;
            window.__resolvePending = null;
            const pending = new Promise(resolve => { window.__resolvePending = resolve; });
            const a = mc.waitForToolsUntil(pending);
            const b = mc.waitForToolsUntil(Promise.resolve(1));
            let missing = null;
            try { mc.waitForToolsUntil(); }
            catch (e) { missing = [e.name, e.message]; }
            return [a === undefined, b === undefined, missing];
        })()""")
        assert out == [True, True, [
            "TypeError",
            "Failed to execute 'waitForToolsUntil' on 'ModelContext': "
            "1 argument required, but only 0 present."]]
        await page.run_until_idle()
        assert provider.ready == [False]
        page.evaluate("window.__resolvePending()")
        (await page.run_until_idle())
        assert provider.ready == [False, True]
    finally:
        (await page.close())

    insecure = await _new_page(webmcp_browser, url="http://insecure.test/")
    try:
        assert insecure.evaluate("document.modelContext === undefined") is True
        assert insecure.evaluate("(() => { try { document.modelContext = 1; "
                                 "return document.modelContext === undefined; } "
                                 "catch (e) { return e.name; } })()") in (True, "TypeError")
    finally:
        (await insecure.close())


async def test_cross_origin_tools_permissions_policy_and_allow_delegation():
    top_body = """<body><iframe allow="tools" src="https://b.test/frame"></iframe><script>
        (async () => {
            const mc = document.modelContext;
            await mc.registerTool({name: 'same', description: 'd',
                execute: () => 'same-ok'});
            await mc.registerTool({name: 'shared', description: 'd',
                execute: () => 'shared-ok'}, {exposedTo: ['https://b.test']});
            window.topReady = true;
        })();
    </script></body>"""

    def loader(url, request):
        if url == "https://a.test/top":
            return {"status": 200, "headers": {"content-type": "text/html"},
                    "body": top_body}
        if url == "https://a.test/noallow":
            return {"status": 200, "headers": {"content-type": "text/html"},
                    "body": '<body><iframe src="https://b.test/frame"></iframe></body>'}
        if url == "https://a.test/denied":
            return {"status": 200, "headers": {
                        "content-type": "text/html", "permissions-policy": "tools=()"},
                    "body": "<body></body>"}
        if url == "https://b.test/frame":
            return {"status": 200, "headers": {"content-type": "text/html"},
                    "body": "<body></body>"}
        return {"status": 404, "body": ""}

    browser = (await Browser(
        real_network=False, resource_loader=loader, stub_logging="off",
        idl_path=idl_path("darwin"), environment={"timezone": "UTC"},
    ).__aenter__())
    denied_tools = ["NotAllowedError",
                    'Access to the feature "tools" is disallowed by permissions policy.']
    try:
        page = browser.new_profile().new_page()
        await page.goto("https://a.test/top")
        await page.wait_for("frames.length === 1 && window.topReady === true", timeout=3)
        frame = page.executor.call(
            lambda: page.document.fn_querySelectorAll("iframe")[0]
            ._child_services._page_realm.page)
        frame_out = await _run_async(frame, r"""(async () => {
            const out = {};
            const run = async (name, fn) => {
                try { out[name] = JSON.parse(JSON.stringify(await fn())); }
                catch (e) { out[name] = [e.name, e.message]; }
            };
            const mc = document.modelContext;
            out.hasMc = !!mc;
            await run('tools_default', async () =>
                (await mc.getTools()).map(t => [t.name, t.origin]));
            await run('tools_from_top', async () =>
                (await mc.getTools({fromOrigins: ['https://a.test']}))
                    .map(t => [t.name, t.origin]));
            await run('tools_from_b', async () =>
                (await mc.getTools({fromOrigins: ['https://b.test']}))
                    .map(t => [t.name, t.origin]));
            const all = await mc.getTools({fromOrigins: ['https://a.test']});
            const shared = all.find(t => t.name === 'shared');
            out.shared = shared ? [shared.window === window.top, shared.origin] : null;
            await run('exec_shared', async () => await mc.executeTool(shared, {}));
            return out;
        })()""")
        assert frame_out == {
            "hasMc": True,
            "tools_default": [],
            "tools_from_top": [["shared", "https://a.test"]],
            "tools_from_b": [],
            "shared": [True, "https://a.test"],
            "exec_shared": "shared-ok",
        }
        top_out = await _run_async(page, r"""(async () => {
            const mc = document.modelContext;
            return {
                topTools: (await mc.getTools()).map(t => t.name),
                topFromB: (await mc.getTools({fromOrigins: ['https://b.test']}))
                    .map(t => t.name),
            };
        })()""")
        assert top_out == {"topTools": ["same", "shared"],
                           "topFromB": ["same", "shared"]}
        (await page.close())

        denied = browser.new_profile().new_page()
        await denied.goto("https://a.test/denied")
        denied_out = await _run_async(denied, r"""(async () => {
            const out = {};
            const run = async (name, fn) => {
                try { out[name] = JSON.parse(JSON.stringify(await fn())); }
                catch (e) { out[name] = [e.name, e.message]; }
            };
            const mc = document.modelContext;
            await run('get', () => mc.getTools());
            await run('register', () => mc.registerTool(
                {name: 'x', description: 'd', execute: () => 'x'}));
            return out;
        })()""")
        assert denied_out == {"get": denied_tools, "register": denied_tools}
        (await denied.close())

        page2 = browser.new_profile().new_page()
        await page2.goto("https://a.test/noallow")
        await page2.wait_for("frames.length === 1", timeout=3)
        frame2 = page2.executor.call(
            lambda: page2.document.fn_querySelectorAll("iframe")[0]
            ._child_services._page_realm.page)
        noallow_out = await _run_async(frame2, r"""(async () => {
            const out = {};
            const run = async (name, fn) => {
                try { out[name] = JSON.parse(JSON.stringify(await fn())); }
                catch (e) { out[name] = [e.name, e.message]; }
            };
            const mc = document.modelContext;
            await run('get', () => mc.getTools());
            await run('register', () => mc.registerTool(
                {name: 'x', description: 'd', execute: () => 'x'}));
            return out;
        })()""")
        assert noallow_out == {"get": denied_tools, "register": denied_tools}
        (await page2.close())
    finally:
        (await browser.close())
