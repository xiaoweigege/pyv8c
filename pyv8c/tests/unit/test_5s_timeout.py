"""Exercise the example's completion and timeout paths without network access."""

import asyncio
import importlib.util
from pathlib import Path
import sys

import pytest

pytest.importorskip("pyv8c.pyv8")

from pyv8c.async_api import Browser, Page
from pyv8c.network import registry
from pyv8c.network.curl_cffi import CurlCffiTransport
from pyv8c.network.models import NetworkResponse


FORM = """<!doctype html><title>Order</title>
<form method="post" action="/"><input name="total"></form>
<script src="/order.js"></script>"""
ORDER_JS = """
document.addEventListener("DOMContentLoaded", async () => {
    const response = await fetch("/items.json");
    const prices = await response.json();
    const total = prices.reduce((sum, price) => sum + price, 0);
    setTimeout(() => {
        document.querySelector("input").value = String(total);
        document.querySelector("form").submit();
    }, 20);
});
"""


@pytest.fixture
def example(monkeypatch):
    path = Path(__file__).resolve().parents[3] / "examples/5s/5s.py"
    spec = importlib.util.spec_from_file_location("example_5s", path)
    module = importlib.util.module_from_spec(spec)
    monkeypatch.setattr(sys, "path", sys.path.copy())
    spec.loader.exec_module(module)
    module.URL = "https://offline.test/"
    # The example registers a transport on each run. Keep this fixture local.
    for mapping in (registry._FACTORIES, registry._OPTION_KEYS, registry._ACCEPTS_PROXY):
        monkeypatch.setitem(mapping, "http", mapping["http"].copy())
    return module


async def test_example_waits_for_script_initiated_form_submission(example, monkeypatch):
    # Only the transport responses are fixtures. The page must run the script,
    # fetch the prices and generate the request body itself.
    requests = []
    routes = {
        ("GET", example.URL): ("text/html", FORM),
        ("GET", example.URL + "order.js"): ("text/javascript", ORDER_JS),
        ("GET", example.URL + "items.json"): ("application/json", "[13, 17, 12]"),
        ("POST", example.URL): ("text/html", "<title>Order received</title>"),
    }

    async def local_response(self, request):
        requests.append(request)
        content_type, body = routes[request.method, request.url]
        return NetworkResponse(request.url, headers={"content-type": content_type}, body=body)

    monkeypatch.setattr(CurlCffiTransport, "_single_call", local_response)
    example.Browser = lambda **options: Browser(**{**options, "geoip": None})
    result = await example.run(proxy=None, timeout=3)
    assert [(r.method, r.url) for r in requests] == list(routes)
    assert requests[-1].body == b"total=42"
    assert requests[-1].mode == "navigate" and requests[-1].top_level_navigation
    assert (result["method"], result["url"], result["status"]) == ("POST", example.URL, 200)


@pytest.mark.parametrize("stall, message", [
    ("profile", "初始化 Profile"),
    ("navigation", "加载文档"),
    ("no_post", "未观察到"),
])
async def test_example_timeout_reports_stage_and_closes_browser(example, stall, message, monkeypatch):
    browser = Browser(real_network=False, threaded_pages=True, cache=False,
                      resource_loader=lambda *_: "<title>Offline</title>")
    example.Browser = lambda **kwargs: browser
    cancelled = asyncio.Event()

    async def hang(*args, **kwargs):
        try:
            await asyncio.Event().wait()
        finally:
            cancelled.set()

    if stall == "profile":
        browser.new_profile_async = hang
    elif stall == "navigation":
        monkeypatch.setattr(Page, "goto", hang)

    async with asyncio.timeout(3):
        with pytest.raises(TimeoutError, match=message):
            await example.run(proxy=None, timeout=0.4)
    assert browser.closed
    assert cancelled.is_set() == (stall != "no_post")
