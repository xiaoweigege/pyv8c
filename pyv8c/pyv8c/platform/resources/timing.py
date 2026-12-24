"""Resource timing records shared by element loads and script-initiated requests."""
from urllib.parse import urlsplit

from .response import header_value, response_resource_facts

#: Chrome's initiatorType for a request a script issues through the Fetch/XHR APIs.
SCRIPT_INITIATORS = {"fetch": "fetch", "xhr": "xmlhttprequest", "beacon": "beacon"}


def request_initiator(request):
    """The initiatorType Chrome reports for a JS-issued request, or ``None``."""
    if not isinstance(request, dict):
        return None
    return SCRIPT_INITIATORS.get(str(request.get("resource_type") or ""))


def network_phases(start, end, *, secure, reused):
    """The network phases of one request, in the order Chrome reports them.

    A reused connection skips the lookup and connect phases; a fresh one walks
    through them before the request leaves.
    """
    span = max(float(end) - float(start), 0.0)
    start, end = float(start), float(end)
    response = start + span * 0.9
    if reused or span <= 0.0:
        request = start + min(0.35, span * 0.05)
        connect_start, connect_end = start, start
        secure_start = start if secure else 0.0
    else:
        connect_start = start + min(0.3, span * 0.02)
        secure_start = connect_start + min(0.6, span * 0.03)
        connect_end = start + span * 0.22
        request = connect_end + min(0.12, span * 0.01)
    return dict(
        fetchStart=start, domainLookupStart=start, domainLookupEnd=start,
        connectStart=connect_start, connectEnd=connect_end,
        secureConnectionStart=secure_start,
        requestStart=request, responseStart=response, responseEnd=end,
        finalResponseHeadersStart=response, firstInterimResponseStart=0.0,
        redirectStart=0.0, redirectEnd=0.0)


def _origin(url):
    parts = urlsplit(str(url or ""))
    if parts.scheme.lower() not in ("http", "https"):
        return None
    return parts.scheme.lower(), parts.netloc.lower()


def _connection_reused(performance, url):
    """Whether this document already has a connection to the URL's origin."""
    origin = _origin(url)
    if origin is None:
        return True
    return any(record.get("kind") in ("navigation", "resource")
               and _origin(record.get("name")) == origin
               for record in performance.records())


#: Timing phases Chrome hides when a cross-origin response lacks Timing-Allow-Origin.
_UNEXPOSED_PHASES = (
    "redirectStart", "redirectEnd", "domainLookupStart", "domainLookupEnd",
    "connectStart", "connectEnd", "secureConnectionStart", "requestStart",
    "responseStart", "firstInterimResponseStart", "finalResponseHeadersStart",
)


def _document_origin(performance):
    navigation = performance.navigation() if hasattr(performance, "navigation") else None
    return _origin((navigation or {}).get("name"))


def _timing_allowed(response, origin):
    """Whether a response's Timing-Allow-Origin header lets *origin* read timings."""
    raw = header_value(getattr(response, "headers", None), "timing-allow-origin", "")
    for value in raw.split(","):
        value = value.strip()
        if value == "*" or _origin(value) == origin:
            return True
    return False


def _unexposed(phases, facts):
    """What a cross-origin response without Timing-Allow-Origin reports: zeros."""
    return (
        {**phases, **{name: 0.0 for name in _UNEXPOSED_PHASES}},
        {**facts, "nextHopProtocol": "", "contentType": "", "contentEncoding": "",
         "transferSize": 0, "encodedBodySize": 0, "decodedBodySize": 0,
         "responseStatus": 0, "serverTiming": ()},
    )


#: Chrome reports a fixed header allowance for a document inside a cross-origin iframe.
_IFRAME_HEADER_BYTES = 300


def cross_origin_frame_facts(facts):
    """What a cross-origin iframe's navigation entry reports about its response.

    The embedder must not learn the document's protocol, coding or compressed
    sizes: Chrome reports an empty protocol and coding, the decoded size for
    both body sizes, and that size plus a fixed header allowance as the transfer.
    """
    decoded = int(facts.get("decodedBodySize", 0) or 0)
    return {**facts, "nextHopProtocol": "", "contentEncoding": "",
            "encodedBodySize": decoded, "transferSize": decoded + _IFRAME_HEADER_BYTES}


def record_resource_timing(performance, *, initiator, url, start, end, response,
                           render_blocking=False):
    """Hand a realm one ``resource`` record: the URL, the initiator and the span."""
    if urlsplit(str(url or "")).scheme.lower() not in ("http", "https"):
        return
    facts = response_resource_facts(response)
    phases = network_phases(start, end, secure=str(url).startswith("https:"),
                            reused=_connection_reused(performance, url))
    origin = _document_origin(performance)
    if (origin is not None and _origin(url) != origin
            and not _timing_allowed(response, origin)):
        phases, facts = _unexposed(phases, facts)
    performance.record(
        "resource",
        name=url,
        initiator=str(initiator),
        start=start,
        end=end,
        renderBlockingStatus="blocking" if render_blocking else "non-blocking",
        **phases,
        **facts,
    )


def finish_script_request(performance, initiator, url, start, response):
    """Record one script-initiated request on the timeline that issued it."""
    record_resource_timing(
        performance, initiator=initiator,
        url=str(getattr(response, "url", "") or url),
        start=start, end=performance.clock.now_ms(), response=response)
