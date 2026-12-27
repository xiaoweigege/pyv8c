"""Convert between resource payloads and the Web Response on their owner."""
from ...foundation.arguments import is_nullish
from ...foundation.host_errors import LoadFailure
from ...network.models import NetworkResponse
from ...web.fetch.response import Response
from .local import LocalExtensionResponse


def plain_response(value, url, *, allow_stream=False):
    """Copy response values out of their transport or host representation."""
    if isinstance(value, dict):
        body = value.get('body', '')
        headers = value.get('headers', {})
        status, status_text = value.get('status', 200), value.get('statusText', 'OK')
        redirected, kind = value.get('redirected', False), value.get('type', 'basic')
        redirect_crossed = value.get('redirectCrossed', False)
        url = value.get('url') or url
    elif isinstance(value, (str, bytes)) or value is None:
        body, headers, status, status_text, redirected, kind = str(value) if value is None else value, {}, 200, 'OK', False, 'basic'
        redirect_crossed = False
    else:
        body, headers = value.body, value.headers
        headers = getattr(headers, '_data', headers)
        status, status_text = value.status, value.status_text
        redirected, kind = value.redirected, value.type
        redirect_crossed = getattr(value, 'redirect_crossed',
                                   getattr(value, '_redirect_crossed', False))
        url = value.url or url
    if isinstance(body, (bytearray, memoryview)):
        body = bytes(body)
    if body is not None and not isinstance(body, (str, bytes)):
        from ...web.bom.compression_streams import ReadableStream
        if not allow_stream or not isinstance(body, ReadableStream):
            raise LoadFailure('resource response body is not plain data')
    if not isinstance(headers, dict):
        raise LoadFailure('resource response headers are not plain data')
    normalized = {}
    for name, item in headers.items():
        if isinstance(item, (list, tuple)) and all(isinstance(part, str) for part in item):
            item = list(item)
        elif not isinstance(item, str):
            raise LoadFailure('resource response headers are not plain data')
        if not isinstance(name, str):
            raise LoadFailure('resource response headers are not plain data')
        normalized[name.lower()] = item
    extra = {}
    if isinstance(value, dict):
        for field in ('download_size', 'header_size', 'response_size', 'http_version'):
            if field in value:
                extra[field] = value[field]
    elif value is not None and not isinstance(value, (str, bytes)):
        for field in ('download_size', 'header_size', 'response_size', 'http_version'):
            if hasattr(value, field):
                extra[field] = getattr(value, field)
    return NetworkResponse(url=str(url), body=body, status=int(status), status_text=str(status_text),
                           headers=normalized,
                           redirected=bool(redirected), type=str(kind),
                           redirect_crossed=bool(redirect_crossed), **extra)


def loader_response(value, target, *, allow_stream=False):
    if isinstance(value, dict):
        value = Response(value.get('body', ''), {**value, 'url': target})
    elif isinstance(value, (str, bytes)) or value is None:
        return NetworkResponse(url=target, body=str(value) if value is None else value,
                               status_text='', type='default')
    return plain_response(value, target, allow_stream=allow_stream)


def header_value(headers, name, default=""):
    if headers is None:
        return default
    getter = getattr(headers, "fn_get", None)
    if getter is not None:
        try:
            value = getter(name)
        except Exception:
            return default
    elif isinstance(headers, dict):
        value = headers.get(name)
    else:
        try:
            value = headers.get(name)
        except Exception:
            return default
    return default if is_nullish(value) else str(value)


def server_timing(headers):
    """The ``Server-Timing`` header as Chrome's PerformanceServerTiming fields."""
    raw = header_value(headers, "server-timing", "")
    if not raw:
        return ()
    entries = []
    for metric in raw.split(","):
        parts = [part.strip() for part in metric.split(";") if part.strip()]
        if not parts:
            continue
        name, duration, description = parts[0], 0.0, ""
        for part in parts[1:]:
            key, _, value = part.partition("=")
            key = key.strip().lower()
            value = value.strip().strip('"')
            if key == "dur":
                try:
                    duration = float(value)
                except ValueError:
                    duration = 0.0
            elif key == "desc":
                description = value
        entries.append({"name": name, "duration": duration, "description": description})
    return tuple(entries)


#: MIME types Fetch treats as JavaScript; Chrome reports them all as ``text/javascript``.
_JAVASCRIPT_MIME_TYPES = frozenset({
    "application/ecmascript", "application/javascript", "application/x-ecmascript",
    "application/x-javascript", "text/ecmascript", "text/javascript", "text/javascript1.0",
    "text/javascript1.1", "text/javascript1.2", "text/javascript1.3", "text/javascript1.4",
    "text/javascript1.5", "text/jscript", "text/livescript", "text/x-ecmascript",
    "text/x-javascript",
})


def response_resource_facts(response):
    """Chrome resource timing fields derived from a response's transfer."""
    headers = getattr(response, "headers", None)
    body = getattr(response, "body", None)
    if isinstance(body, (bytes, bytearray, memoryview)):
        decoded = len(body)
    elif isinstance(body, str):
        decoded = len(body.encode("utf-8"))
    else:
        decoded = 0
    download = int(getattr(response, "_download_size", 0) or getattr(response, "download_size", 0) or 0)
    header_size = int(getattr(response, "_header_size", 0) or getattr(response, "header_size", 0) or 0)
    response_size = int(getattr(response, "_response_size", 0) or getattr(response, "response_size", 0) or 0)
    encoded = download or decoded
    transfer = response_size or (encoded + header_size if header_size else 0)
    content_type = header_value(headers, "content-type", "").split(";", 1)[0].strip().lower()
    if content_type in _JAVASCRIPT_MIME_TYPES:
        content_type = "text/javascript"
    return {
        "nextHopProtocol": str(getattr(response, "_http_version", "")
                               or getattr(response, "http_version", "") or ""),
        "contentType": content_type,
        "contentEncoding": header_value(headers, "content-encoding", ""),
        "transferSize": transfer,
        "encodedBodySize": encoded,
        "decodedBodySize": decoded,
        "responseStatus": int(getattr(response, "status", 0) or 0),
        "serverTiming": server_timing(headers),
    }


def web_response(raw, services):
    """Build the Web-facing response on the receiving Realm's owner."""
    response = Response(raw.body, {
        'status': raw.status, 'statusText': raw.status_text, 'url': raw.url,
        'headers': raw.headers, 'redirected': raw.redirected, 'type': raw.type,
    }, services=services)
    response._redirect_crossed = raw.redirect_crossed
    response._redirect_hops = raw.redirect_hops
    response._redirect_span = raw.redirect_span
    if hasattr(raw, "_connection_reused"):
        response._connection_reused = raw._connection_reused
    response._local_extension = isinstance(raw, LocalExtensionResponse)
    for field in ("download_size", "header_size", "response_size", "http_version"):
        if hasattr(raw, field):
            setattr(response, "_" + field, getattr(raw, field))
    return response
