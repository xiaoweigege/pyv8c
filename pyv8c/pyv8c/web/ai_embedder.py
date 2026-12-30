"""``SemanticEmbedder``: embeddings API.  No model runs by default.

The API surface, permission checks, abort handling and in-flight quota live here;
an embedding backend can be supplied through ``semantic_embedder_provider`` on the
services bundle (or its ``context_services``) when one is available.
"""

from pyv8c import pyv8

from ..idl import interface
from ..foundation.arguments import (
    MISSING,
    IdlArgumentError,
    abort_signal,
    boolean,
    callback_value,
    dictionary,
    dom_string,
    missing_error,
    sequence,
)
from ..foundation.error_policy import control_exceptions
from ..foundation.realm import post_or_call
from ..web.dom.events import EventTarget, _install_handler_slots
from ..web.fetch.events import ProgressEvent
from ..web.page_errors import PageError, PageTypeError, dom_exception, js_error_value

__all__ = ["CreateMonitor", "SemanticEmbedder"]

MESSAGE_INVALID_CONTEXT = "The execution context is not valid."
MESSAGE_SESSION_DESTROYED = "The model execution session has been destroyed."
MESSAGE_PERMISSION_POLICY = "Access denied because the Permission Policy is not enabled."
MESSAGE_UNSUPPORTED_SPACE = "The requested embedding space is not supported."
MESSAGE_UNABLE_TO_CREATE = (
    "The device is unable to create a session to run the model. "
    "Please check the result of availability() first."
)
MESSAGE_QUOTA = (
    "Too many embed() calls are in flight for this embedder; wait for earlier ones to settle."
)
MAX_IN_FLIGHT = 32

_TASK_TYPES = frozenset((
    "semantic-similarity", "clustering", "classification",
    "retrieval-query", "retrieval-document",
))
_AVAILABILITY = frozenset(("unavailable", "downloadable", "downloading", "available"))


def _realm_services(services):
    return getattr(services, "realm_services", services)


def _is_undefined(value):
    return value is MISSING or value is pyv8.Undefined


def _context_valid(services):
    realm = _realm_services(services)
    if realm is None:
        return False
    try:
        context = getattr(realm, "v8_context", None)
    except Exception:  # noqa: BLE001 - a torn-down realm may throw from its properties
        return False
    if context is None:
        return False
    closed = getattr(context, "is_closed", None)
    return not (callable(closed) and closed())


def _permission_allowed(realm, feature):
    allowed = getattr(realm, "permission_allowed", None)
    return True if not callable(allowed) else bool(allowed(feature))


def _provider(services):
    realm = _realm_services(services)
    for owner in (getattr(services, "context_services", None), services, realm):
        if owner is None:
            continue
        provider = getattr(owner, "semantic_embedder_provider", None)
        if provider is not None:
            return provider
    return None


def _provider_spaces(provider):
    if provider is None:
        return []
    spaces_fn = getattr(provider, "spaces", None)
    if not callable(spaces_fn):
        return []
    raw = spaces_fn() or ()
    spaces = []
    for item in raw:
        if isinstance(item, dict):
            space = item.get("embeddingSpace", item.get("embedding_space"))
            shutdown = item.get("shutdownDate", item.get("shutdown_date"))
        else:
            space = getattr(item, "embeddingSpace",
                            getattr(item, "embedding_space", None))
            shutdown = getattr(item, "shutdownDate",
                               getattr(item, "shutdown_date", None))
        if space is not None:
            spaces.append((str(space), shutdown))
    return spaces


def _provider_availability(provider, space):
    if provider is not None:
        availability_fn = getattr(provider, "availability", None)
        if callable(availability_fn):
            result = availability_fn(space)
            if result in _AVAILABILITY:
                return result
            return "unavailable"
        if any(name == space for name, _ in _provider_spaces(provider)):
            return "available"
    return "unavailable"


def _call(callback, receiver, *args):
    if callback is None or callback is pyv8.Undefined:
        return None
    if isinstance(callback, pyv8.JSObject):
        return callback.call(receiver, *args)
    return callback(*args)


def _throw_abort_reason(signal):
    reason = signal._reason
    if isinstance(reason, BaseException):
        raise reason
    if reason is pyv8.Undefined or reason is None:
        raise dom_exception("AbortError", "The request has been aborted.")
    raise PageError(str(reason) or "Aborted")


def _reject_abort(reject, signal):
    reason = signal._reason
    reject(js_error_value(reason) if isinstance(reason, BaseException) else reason)


def _parse_core_options(options, interface_name, member, *, required=True):
    prefix = f"Failed to execute '{member}' on '{interface_name}': "
    if options is MISSING:
        if required:
            raise missing_error(interface_name, member, 1, 0, constructor=False)
        options = pyv8.Undefined
    settings = dictionary(options)
    embedding_space = settings.get("embeddingSpace", MISSING)
    if _is_undefined(embedding_space):
        raise PageTypeError(
            prefix + "Failed to read the 'embeddingSpace' property from "
            "'SemanticEmbedderCreateCoreOptions': Required member is undefined.")
    return dom_string(embedding_space), settings, prefix


@interface("CreateMonitor", "EventTarget")
class CreateMonitor(EventTarget):
    """The monitor object a ``create()`` monitor callback receives."""

    def __init__(self, services=None, signal=None, **_):
        super().__init__(services=services)
        self._signal = signal
        self._last_downloaded = None

    def get_ondownloadprogress(self): return self._get_handler("downloadprogress")
    def set_ondownloadprogress(self, value): self._set_handler("downloadprogress", value)

    def _on_download_progress(self, downloaded, total):
        if self._signal is not None and self._signal.get_aborted():
            return
        if self._last_downloaded is not None and downloaded <= self._last_downloaded:
            return
        self._last_downloaded = downloaded
        self._dispatch_event(ProgressEvent("downloadprogress", {
            "isTrusted": True,
            "lengthComputable": True,
            "loaded": downloaded,
            "total": total,
        }))


_install_handler_slots(CreateMonitor, ("ondownloadprogress",))


def _read_text_input(item, prefix):
    if isinstance(item, str):
        return item
    if isinstance(item, (dict, pyv8.JSObject)):
        settings = dictionary(item)
        raw_type = settings.get("type", MISSING)
        if _is_undefined(raw_type):
            raise PageTypeError(
                prefix + "Failed to read the 'type' property from "
                "'SemanticEmbedderInput': Required member is undefined.")
        type_name = dom_string(raw_type)
        if type_name != "text":
            raise PageTypeError(
                prefix + f"The provided value '{type_name}' is not a valid enum "
                "value of type SemanticEmbedderInputType.")
        raw_value = settings.get("value", MISSING)
        if _is_undefined(raw_value):
            raise PageTypeError(
                prefix + "Failed to read the 'value' property from "
                "'SemanticEmbedderInput': Required member is undefined.")
        return dom_string(raw_value)
    return dom_string(item)


def _is_iterable_object(value):
    if isinstance(value, (list, tuple)):
        return True
    if isinstance(value, pyv8.JSObject):
        try:
            return callable(value._iterator_method())
        except Exception:  # noqa: BLE001 - a hostile @@iterator is not iterable here
            return False
    return False


def _convert_inputs(value, prefix):
    if isinstance(value, str):
        return [value]
    if _is_iterable_object(value):
        try:
            items = sequence(value)
        except IdlArgumentError as exc:
            raise PageTypeError(prefix + str(exc)) from exc
        return [_read_text_input(item, prefix) for item in items]
    if isinstance(value, (dict, pyv8.JSObject)):
        return [_read_text_input(value, prefix)]
    return [dom_string(value)]


def _embed_options(options, prefix):
    if options is MISSING or options is pyv8.Undefined:
        settings = {}
    else:
        try:
            settings = dictionary(options)
        except IdlArgumentError as exc:
            raise PageTypeError(prefix + str(exc)) from exc
    raw_signal = settings.get("signal", pyv8.Undefined)
    signal = abort_signal(raw_signal)
    raw_task = settings.get("taskType", MISSING)
    task_type = None
    if not _is_undefined(raw_task):
        task_type = dom_string(raw_task)
        if task_type not in _TASK_TYPES:
            raise PageTypeError(
                prefix + f"The provided value '{task_type}' is not a valid enum value "
                "of type SemanticEmbedderTaskType.")
    return signal, task_type


def _normalize_embeddings(space, result):
    if isinstance(result, dict):
        embeddings = result.get("embeddings", ())
    else:
        embeddings = result
    converted = []
    for embedding in embeddings or ():
        if isinstance(embedding, dict):
            values = embedding.get("values", ())
            embedding_space = embedding.get("embeddingSpace", space)
        else:
            values = getattr(embedding, "values", ())
            embedding_space = getattr(embedding, "embeddingSpace", space)
        if isinstance(values, pyv8.JSObject):
            values = values.to_python() if hasattr(values, "to_python") else list(values)
        array = pyv8.JSTypeArray(list(values), pyv8.ArrayType.Float32Array)
        converted.append({"values": array, "embeddingSpace": str(embedding_space)})
    return {"embeddings": converted}


class _EmbedRequest:
    """One in-flight ``embed()`` call; mirrors Blink's EmbedRequest."""

    def __init__(self, embedder, resolver, reject, request_id, signal):
        self.embedder = embedder
        self.resolver = resolver
        self.reject = reject
        self.request_id = request_id
        self.signal = signal
        self.aborted = False
        self.done = False
        if signal is not None:
            signal._subscribe(self._on_abort)

    def _unsubscribe(self):
        if self.signal is not None:
            try:
                self.signal._subscribers.remove(self._on_abort)
            except ValueError:
                pass

    def _on_abort(self):
        if self.done or self.aborted:
            return
        self.aborted = True
        self._unsubscribe()
        self.embedder._cancel_embed(self.request_id)
        _reject_abort(self.reject, self.signal)

    def complete(self, result):
        if self.done:
            return
        self.done = True
        self._unsubscribe()
        self.embedder._on_request_settled(self)
        if self.aborted:
            return
        if result is None:
            self.reject(js_error_value(dom_exception(
                "InvalidStateError", MESSAGE_SESSION_DESTROYED)))
            return
        self.resolver(_normalize_embeddings(self.embedder._embedding_space, result))


@interface("SemanticEmbedder", None)
class SemanticEmbedder:
    """One embedding session, bound to one embedding space."""

    def __init__(self, services=None, embedding_space="", provider=None,
                 _realm=None, **_):
        self._services = services if services is not None else _realm
        self._embedding_space = str(embedding_space)
        self._provider = provider if provider is not None else _provider(self._services)
        self._destroyed = False
        self._in_flight = 0
        self._next_request_id = 0
        self._requests = {}

    def _realm(self):
        return _realm_services(self._services)

    def _valid_context(self):
        return _context_valid(self._services)

    def get_embeddingSpace(self):
        return self._embedding_space

    # --- static API ---------------------------------------------------------------

    @staticmethod
    def fn_availability(_realm, options=MISSING, *_extra):
        space, _settings, _prefix = _parse_core_options(
            options, "SemanticEmbedder", "availability")
        if not _context_valid(_realm):
            raise dom_exception("InvalidStateError", MESSAGE_INVALID_CONTEXT)
        realm = _realm_services(_realm)
        promise, resolve, _reject = realm.make_promise()
        if not _permission_allowed(realm, "semantic-embedder"):
            resolve("unavailable")
            return promise
        provider = _provider(_realm)
        resolve(_provider_availability(provider, space))
        return promise

    @staticmethod
    def fn_create(_realm, options=MISSING, *_extra):
        if options is MISSING:
            raise missing_error("SemanticEmbedder", "create", 1, 0, constructor=False)
        space, settings, prefix = _parse_core_options(
            options, "SemanticEmbedder", "create")
        raw_signal = settings.get("signal", pyv8.Undefined)
        try:
            signal = abort_signal(raw_signal)
        except IdlArgumentError as exc:
            raise PageTypeError(prefix + str(exc)) from exc
        raw_monitor = settings.get("monitor", pyv8.Undefined)
        monitor_callback = None
        if not _is_undefined(raw_monitor):
            try:
                monitor_callback = callback_value(raw_monitor)
            except IdlArgumentError as exc:
                raise PageTypeError(prefix + str(exc)) from exc

        if not _context_valid(_realm):
            raise dom_exception("InvalidStateError", MESSAGE_INVALID_CONTEXT)
        if signal is not None and signal.get_aborted():
            _throw_abort_reason(signal)

        realm = _realm_services(_realm)
        promise, resolve, reject = realm.make_promise()
        if not _permission_allowed(realm, "semantic-embedder"):
            reject(js_error_value(dom_exception(
                "NotAllowedError", MESSAGE_PERMISSION_POLICY)))
            return promise

        state = {"settled": False}

        def unsubscribe():
            if signal is not None:
                try:
                    signal._subscribers.remove(on_abort)
                except ValueError:
                    pass

        def fail(error):
            if state["settled"]:
                return
            state["settled"] = True
            unsubscribe()
            reject(js_error_value(error))

        def succeed(value):
            if state["settled"]:
                return
            state["settled"] = True
            unsubscribe()
            resolve(value)

        def on_abort():
            if state["settled"]:
                return
            state["settled"] = True
            _reject_abort(reject, signal)

        if signal is not None:
            signal._subscribe(on_abort)

        monitor = None
        if monitor_callback is not None:
            monitor = CreateMonitor(services=_realm, signal=signal)
            try:
                _call(monitor_callback, pyv8.Null, monitor)
            except control_exceptions():
                raise
            except BaseException as exc:  # noqa: BLE001 - the page callback's throw rejects
                fail(exc)
                return promise
            if state["settled"]:
                return promise

        provider = _provider(_realm)
        if _provider_availability(provider, space) == "unavailable":
            fail(dom_exception("NotSupportedError", MESSAGE_UNSUPPORTED_SPACE))
            return promise

        if monitor is not None and not state["settled"]:
            monitor._on_download_progress(0, 1)
        if monitor is not None and not state["settled"]:
            monitor._on_download_progress(1, 1)
        if not state["settled"]:
            succeed(SemanticEmbedder(
                services=_realm, embedding_space=space, provider=provider))
        return promise

    @staticmethod
    def fn_params(_realm, *_extra):
        if not _context_valid(_realm):
            raise dom_exception("InvalidStateError", MESSAGE_INVALID_CONTEXT)
        realm = _realm_services(_realm)
        promise, resolve, reject = realm.make_promise()
        if not _permission_allowed(realm, "semantic-embedder"):
            reject(js_error_value(dom_exception(
                "NotAllowedError", MESSAGE_PERMISSION_POLICY)))
            return promise
        spaces = []
        for space, shutdown in _provider_spaces(_provider(_realm)):
            info = {"embeddingSpace": space}
            if shutdown is not None:
                info["shutdownDate"] = float(shutdown)
            spaces.append(info)
        resolve({"supportedSpaces": spaces})
        return promise

    # --- instance API -------------------------------------------------------------

    def _valid_instance_context(self):
        return self._valid_context()

    def fn_embed(self, input=MISSING, options=MISSING, *_extra):
        prefix = "Failed to execute 'embed' on 'SemanticEmbedder': "
        if input is MISSING:
            raise missing_error("SemanticEmbedder", "embed", 1, 0, constructor=False)
        inputs = _convert_inputs(input, prefix)
        signal, task_type = _embed_options(options, prefix)

        if not self._valid_instance_context():
            raise dom_exception("InvalidStateError", MESSAGE_INVALID_CONTEXT)
        if signal is not None and signal.get_aborted():
            _throw_abort_reason(signal)

        realm = self._realm()
        promise, resolve, reject = realm.make_promise()
        if self._destroyed:
            reject(js_error_value(dom_exception(
                "InvalidStateError", MESSAGE_SESSION_DESTROYED)))
            return promise
        if not inputs:
            resolve({"embeddings": []})
            return promise
        if self._in_flight >= MAX_IN_FLIGHT:
            reject(js_error_value(dom_exception("QuotaExceededError", MESSAGE_QUOTA)))
            return promise

        self._in_flight += 1
        self._next_request_id += 1
        request = _EmbedRequest(self, resolve, reject, self._next_request_id, signal)
        self._requests[request.request_id] = request
        self._start_embed(request, inputs, task_type)
        return promise

    def _start_embed(self, request, inputs, task_type):
        provider = self._provider
        embed = getattr(provider, "embed", None) if provider is not None else None
        if callable(embed):
            try:
                outcome = embed(self._embedding_space, list(inputs), task_type,
                                request.complete, request.request_id)
            except control_exceptions():
                raise
            except BaseException:  # noqa: BLE001 - a backend failure closes the session
                post_or_call(self._services, request.complete, None)
                return
            if outcome is not None and not request.done:
                request.complete(outcome)
            return
        post_or_call(self._services, request.complete, None)

    def _cancel_embed(self, request_id):
        provider = self._provider
        cancel = getattr(provider, "cancel", None) if provider is not None else None
        if callable(cancel):
            cancel(request_id)

    def _on_request_settled(self, request):
        self._requests.pop(request.request_id, None)
        if self._in_flight > 0:
            self._in_flight -= 1

    def fn_destroy(self, *_extra):
        self._destroyed = True
        pending = list(self._requests.values())
        for request in pending:
            request.complete(None)
        return pyv8.Undefined
