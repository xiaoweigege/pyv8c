"""``SemanticEmbedder`` surface and provider mapping."""

import json

from pyv8c.async_api import Browser
from pyv8c.engine.idl import idl_path


class _Provider:
    def __init__(self):
        self.embedded = []
        self.cancelled = []

    def spaces(self):
        return [{"embeddingSpace": "test-space", "shutdownDate": 1234.0}]

    def availability(self, space):
        return "available" if space == "test-space" else "unavailable"

    def embed(self, space, inputs, task_type, complete, request_id):
        self.embedded.append((space, list(inputs), task_type, request_id))
        return {"embeddings": [
            {"embeddingSpace": space, "values": [1.0, 2.0, 3.0]}
            for _ in inputs
        ]}

    def cancel(self, request_id):
        self.cancelled.append(request_id)


async def test_semantic_embedder_provider_flow():
    browser = (await Browser(
        stub_logging="off", idl_path=idl_path("darwin"),
        environment={"timezone": "UTC"},
    ).__aenter__())
    try:
        provider = _Provider()
        page = browser.new_profile().new_page()
        page.services.context_services.semantic_embedder_provider = provider
        (await page.set_content("<body></body>", url="https://example.test/",
                                wait_until="commit"))
        page.evaluate("""window.__out = null; window.__err = null;
        (async () => { try {
            const out = {};
            out.availability = await SemanticEmbedder.availability(
                {embeddingSpace: 'test-space'});
            out.missing = await SemanticEmbedder.availability(
                {embeddingSpace: 'other'});
            out.params = await SemanticEmbedder.params();
            const embedder = await SemanticEmbedder.create(
                {embeddingSpace: 'test-space'});
            out.space = embedder.embeddingSpace;
            const result = await embedder.embed(['hello', 'world'],
                {taskType: 'semantic-similarity'});
            out.embeddings = result.embeddings.map(
                item => [item.embeddingSpace, Array.from(item.values)]);
            out.destroyed = embedder.destroy() === undefined;
            window.__out = JSON.stringify(out);
        } catch (e) { window.__err = String(e && e.stack || e); } })()""")
        (await page.run_until_idle())
        assert page.evaluate("window.__err === null") is True
        out = json.loads(page.evaluate("window.__out"))
        assert out["availability"] == "available"
        assert out["missing"] == "unavailable"
        assert out["params"] == {"supportedSpaces": [{
            "embeddingSpace": "test-space", "shutdownDate": 1234.0}]}
        assert out["space"] == "test-space"
        assert out["embeddings"] == [
            ["test-space", [1.0, 2.0, 3.0]],
            ["test-space", [1.0, 2.0, 3.0]],
        ]
        assert out["destroyed"] is True
        assert provider.embedded == [
            ("test-space", ["hello", "world"], "semantic-similarity", 1)]
    finally:
        (await browser.close())


async def test_semantic_embedder_argument_and_abort_errors():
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
            const run = (name, fn) => { try { out[name] = fn(); }
                catch (e) { out[name] = [e.name, e.message]; } };
            run('availability_missing', () => SemanticEmbedder.availability());
            run('availability_bad', () => SemanticEmbedder.availability({}));
            return out;
        })())"""))
        assert result["availability_missing"] == [
            "TypeError",
            "Failed to execute 'availability' on 'SemanticEmbedder': "
            "1 argument required, but only 0 present."]
        assert result["availability_bad"] == [
            "TypeError",
            "Failed to execute 'availability' on 'SemanticEmbedder': Failed to read "
            "the 'embeddingSpace' property from 'SemanticEmbedderCreateCoreOptions': "
            "Required member is undefined."]
        page.evaluate("""window.__abort = null;
        (async () => {
            const c = new AbortController(); c.abort('why');
            try { await SemanticEmbedder.create({embeddingSpace: 'x', signal: c.signal}); }
            catch (e) { window.__abort = [e.name, e.message]; }
        })()""")
        (await page.run_until_idle())
        assert page.evaluate("JSON.stringify(window.__abort)") == '["Error","why"]' 
    finally:
        (await browser.close())
