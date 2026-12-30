"""Support types and helpers for WebMCP's ``ModelContext``.

Tool snapshots, invocation handles, tool events, validation helpers and the
small records ``ModelContext`` keeps for registrations, executions and
continuation tokens live here so the interface module stays readable.
"""

import logging
import re

from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import (
    MISSING,
    IdlArgumentError,
    abort_signal,
    boolean,
    callback_value,
    dictionary,
    dom_string,
    event_constructor_arguments,
    event_init,
    is_nullish,
    missing_error,
    sequence,
    usv_string,
)
from ...foundation.error_policy import control_exceptions
from ...foundation.urls import origin_string, serialize_origin
from ..bom.utils import is_secure_context
from ..clone import js_helper
from ..page_errors import PageTypeError, dom_exception, js_error_value
from .events import Event

logger = logging.getLogger(__name__)


INTERFACE = "ModelContext"
MSG_PERMISSION = "Access to the feature \"tools\" is disallowed by permissions policy."
MSG_INACTIVE = "The document is not active."
MSG_TARGET_FRAME = "Target frame is not accessible."
MSG_NOT_FOUND = "The requested tool was not found or is not accessible."
MSG_DATA = "Failed to parse tool input arguments."
MSG_OPERATION = "Tool execution failed."
MSG_ABORT = "Tool execution aborted."
MSG_TOKEN_FORMAT = "Invalid or already redeemed continuation token."
MSG_TOKEN_REDEEM = "Continuation token could not be redeemed."
MSG_NOT_RUNNING = (
    "Cannot request a continuation token for a tool that is not currently running."
)
MSG_RESUMED = (
    "Cannot request a continuation token from a resumed tool continuation."
)
MSG_ONE_TOKEN = (
    "Cannot request more than one continuation token per tool invocation."
)
MSG_WAIT_WARNING = (
    "WebMCP: This page's tools have not been ready for 10 seconds, waiting on "
    "a promise passed to waitForToolsUntil(). Agents delay using the page "
    "until its tools are ready, and may stop waiting before then."
)

_TOKEN_RE = re.compile(
    r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"
)
_ASCII_TOOL_NAME = re.compile(r"^[A-Za-z0-9_.-]+$")


def _prefix(interface_name, member):
    return f"Failed to execute '{member}' on '{interface_name}': "


def _realm_services(services):
    return getattr(services, "realm_services", services)


def _provider(services):
    realm = _realm_services(services)
    for owner in (getattr(services, "context_services", None), services, realm):
        if owner is None:
            continue
        provider = getattr(owner, "model_context_provider", None)
        if provider is not None:
            return provider
    return None


def _context(services):
    realm = _realm_services(services)
    context = getattr(realm, "v8_context", None)
    return context if context is not None else pyv8.current_context()


def _js_helper(services, source, *args):
    context = _context(services)
    if context is None:
        raise PageTypeError("The execution context is not valid.")
    helper = js_helper(context, source)
    return helper(*args)


def _reject(realm, reason):
    promise, _resolve, reject = realm.make_promise()
    reject(reason)
    return promise


def _reject_error(realm, error):
    return _reject(realm, js_error_value(error))


def _reject_dom(realm, name, message):
    return _reject_error(realm, dom_exception(name, message))


def _abort_reason(signal):
    reason = signal._reason
    if reason is pyv8.Undefined or reason is None:
        return dom_exception("AbortError", "signal is aborted without reason")
    if isinstance(reason, BaseException):
        return js_error_value(reason)
    return reason


def _unsubscribe(signal, callback):
    if signal is None:
        return
    try:
        signal._subscribers.remove(callback)
    except ValueError:
        pass


def _document_origin(document):
    services = getattr(document, "_services", None)
    realm = getattr(services, "realm_services", None)
    origin = getattr(realm, "origin", None)
    if isinstance(origin, tuple):
        return serialize_origin(origin)
    return origin_string(document.get_URL())


def _is_active_document(document):
    if document is None:
        return False
    try:
        if document._browsing_window() is None:
            return False
    except Exception:  # noqa: BLE001 - a torn-down host document is inactive
        return False
    services = getattr(document, "_services", None)
    page = getattr(getattr(services, "_page_realm", None), "page", None)
    if page is not None and (getattr(page, "_discarded", False)
                             or getattr(page, "closed", False)):
        return False
    return True


def _top_window(window):
    current = window
    seen = set()
    while current is not None and id(current) not in seen:
        seen.add(id(current))
        services = getattr(current, "_services", None)
        parent_fn = getattr(services, "parent_window", None)
        parent = parent_fn() if callable(parent_fn) else None
        if parent is None:
            return current
        current = parent
    return current


def _frame_tree_documents(document):
    window = document._browsing_window() if document is not None else None
    if window is None:
        return [document] if document is not None else []
    top = _top_window(window)
    documents = []
    stack = [top]
    seen = set()
    while stack:
        current = stack.pop()
        if current is None or id(current) in seen:
            continue
        seen.add(id(current))
        try:
            children = current._frame_windows()
        except Exception:  # noqa: BLE001 - a frame going away has no children
            children = ()
        stack.extend(reversed(children))
        services = getattr(current, "_services", None)
        doc_services = getattr(services, "document_services", None)
        child_document = getattr(doc_services, "document", None)
        if child_document is not None:
            documents.append(child_document)
    return documents


def _token_store(document):
    window = document._browsing_window() if document is not None else None
    root = _top_window(window) if window is not None else window
    if root is None:
        return {}
    store = getattr(root, "_model_context_tokens", None)
    if store is None:
        store = {}
        root._model_context_tokens = store
    return store


def _as_dictionary(value, name, interface_name, member):
    if value is MISSING:
        raise missing_error(interface_name, member, 1, 0, constructor=False)
    if is_nullish(value) or not isinstance(value, (dict, pyv8.JSObject)):
        raise PageTypeError(
            _prefix(interface_name, member)
            + f"The provided value is not of type '{name}'."
        )
    return dictionary(value)


def _options_dictionary(value, name, interface_name, member):
    if value is MISSING or is_nullish(value):
        return {}
    if not isinstance(value, (dict, pyv8.JSObject)):
        raise PageTypeError(
            _prefix(interface_name, member)
            + f"The provided value is not of type '{name}'."
        )
    return dictionary(value)


def _required_member(settings, name, dictionary_name, prefix):
    value = settings.get(name, MISSING)
    if value is MISSING or value is pyv8.Undefined:
        raise PageTypeError(
            prefix
            + f"Failed to read the '{name}' property from '{dictionary_name}': "
            "Required member is undefined."
        )
    return value


def _schema_member(settings, name, prefix):
    value = settings.get(name, MISSING)
    if value is MISSING or value is pyv8.Undefined:
        return None
    if value is None or value is pyv8.Null:
        raise PageTypeError(
            prefix
            + f"Failed to read the '{name}' property from 'ModelContextTool': "
            "Failed to convert value to 'object'."
        )
    if not isinstance(value, (pyv8.JSObject, dict, list, tuple)) and not callable(value):
        raise PageTypeError(
            prefix
            + f"Failed to read the '{name}' property from 'ModelContextTool': "
            "Failed to convert value to 'object'."
        )
    return value


def _annotations_member(settings, prefix):
    value = settings.get("annotations", MISSING)
    if value is MISSING or value is pyv8.Undefined or value is None or value is pyv8.Null:
        return None
    if not isinstance(value, (pyv8.JSObject, dict)):
        raise PageTypeError(
            prefix
            + "Failed to read the 'annotations' property from 'ModelContextTool': "
            "The provided value is not of type 'ToolAnnotations'."
        )
    entries = dictionary(value)
    return {
        "readOnlyHint": boolean(entries.get("readOnlyHint", False)),
        "untrustedContentHint": boolean(entries.get("untrustedContentHint", False)),
        "consequentialHint": boolean(entries.get("consequentialHint", False)),
        "debugging": boolean(entries.get("debugging", False)),
    }


def _execute_member(settings, prefix):
    value = settings.get("execute", MISSING)
    if value is MISSING or value is pyv8.Undefined:
        raise PageTypeError(
            prefix
            + "Failed to read the 'execute' property from 'ModelContextTool': "
            "Required member is undefined."
        )
    try:
        return callback_value(value)
    except (IdlArgumentError, PageTypeError) as exc:
        raise PageTypeError(
            prefix
            + "Failed to read the 'execute' property from 'ModelContextTool': "
            "The given value is not a function."
        ) from exc


def _sequence_member(settings, name, dictionary_name, prefix):
    value = settings.get(name, MISSING)
    if value is MISSING or value is pyv8.Undefined:
        return None
    if value is None or value is pyv8.Null or not isinstance(
            value, (pyv8.JSObject, dict, list, tuple)):
        raise PageTypeError(
            prefix
            + f"Failed to read the '{name}' property from '{dictionary_name}': "
            "The provided value cannot be converted to a sequence."
        )
    try:
        items = sequence(value)
    except IdlArgumentError as exc:
        raise PageTypeError(
            prefix
            + f"Failed to read the '{name}' property from '{dictionary_name}': {exc}"
        ) from exc
    try:
        return [usv_string(item) for item in items]
    except (IdlArgumentError, pyv8.JSException) as exc:
        raise PageTypeError(
            prefix
            + f"Failed to read the '{name}' property from '{dictionary_name}': {exc}"
        ) from exc


def _signal_member(settings, dictionary_name, prefix):
    value = settings.get("signal", MISSING)
    if value is MISSING or is_nullish(value):
        return None
    try:
        return abort_signal(value)
    except IdlArgumentError as exc:
        raise PageTypeError(
            prefix
            + "Failed to read the 'signal' property from "
            f"'{dictionary_name}': {exc}"
        ) from exc


def _secure_origin_list(strings, list_name):
    """Convert validated strings to origin keys; raise SecurityError if untrusted."""
    origins = []
    for text in strings or ():
        if not is_secure_context(text):
            raise dom_exception(
                "SecurityError",
                f"Only secure origins are allowed in the {list_name} list.",
            )
        origins.append(origin_string(text))
    return origins


def _valid_tool_name(name):
    try:
        encoded = name.encode("utf-8")
    except UnicodeEncodeError:
        return False
    if not 1 <= len(encoded) <= 128:
        return False
    return _ASCII_TOOL_NAME.fullmatch(name) is not None


def _stringify_value(services, value, value_name, prefix):
    try:
        result = _js_helper(services, "(value) => JSON.stringify(value)", value)
    except pyv8.JSException:
        raise
    if result is pyv8.Undefined or result is None:
        raise PageTypeError(prefix + f"invalid {value_name}: toJSON() returns undefined")
    if isinstance(result, (pyv8.JSObject, pyv8.JSValue)):
        result = result._to_string()
    return str(result)


def _parse_schema(text, realm):
    if text is None:
        return pyv8.Null
    try:
        return realm.parse_json(text)
    except (pyv8.JSException, PageTypeError, ValueError):
        return None


def _is_js_object(value):
    return isinstance(value, pyv8.JSObject)


def _is_thenable(value):
    if isinstance(value, pyv8.JSPromise):
        return True
    if isinstance(value, pyv8.JSObject):
        try:
            then = value._get("then")
        except Exception:  # noqa: BLE001 - a hostile getter is not a promise
            return False
        return callable(then) or isinstance(then, pyv8.JSObject)
    return False


def _notify_provider(services, name, *args):
    provider = _provider(services)
    method = getattr(provider, name, None) if provider is not None else None
    if callable(method):
        try:
            return method(*args)
        except control_exceptions():
            raise
        except BaseException:  # noqa: BLE001 - a provider failure must not break the page
            logger.exception("model_context_provider.{} failed", name)
    return None


@interface("Tool", None)
class Tool:
    """An immutable snapshot of a registered tool."""

    def __init__(self, owner=None, record=None, realm_services=None, **_):
        self._owner = owner
        self._tool_id = record.tool_id
        self._name = record.name
        self._description = record.description
        self._title = record.title
        self._document = record.document
        self._origin = record.origin
        if realm_services is not None:
            self._input_schema = _parse_schema(record.input_schema, realm_services)
            self._output_schema = _parse_schema(record.output_schema, realm_services)
            context = getattr(realm_services, "v8_context", None)
            if record.annotations is None:
                self._annotations = pyv8.Null
            elif context is not None:
                annotations = {
                    "readOnlyHint": bool(record.annotations["readOnlyHint"]),
                    "untrustedContentHint": bool(record.annotations["untrustedContentHint"]),
                    "consequentialHint": bool(record.annotations["consequentialHint"]),
                    "debugging": bool(record.annotations["debugging"]),
                }
                self._annotations = context.to_js(annotations)
            else:
                self._annotations = dict(record.annotations)
        else:
            self._input_schema = pyv8.Null
            self._output_schema = pyv8.Null
            self._annotations = pyv8.Null

    def get_name(self): return self._name
    def get_description(self): return self._description
    def get_title(self): return self._title
    def get_window(self):
        if self._document is None:
            return pyv8.Null
        try:
            return self._document.get_defaultView()
        except Exception:  # noqa: BLE001 - a torn-down document has no window
            return pyv8.Null
    def get_origin(self): return self._origin
    def get_inputSchema(self): return self._input_schema
    def get_outputSchema(self): return self._output_schema
    def get_annotations(self): return self._annotations


@interface("ModelContextToolInvocation", None)
class ModelContextToolInvocation:
    """One running tool invocation, handed to its callback options."""

    def __init__(self, model_context=None, invocation_id=None, **_):
        self._model_context = model_context
        self._invocation_id = invocation_id
        self._did_request_token = False

    def fn_requestToken(self, *_extra):
        if self._model_context is None:
            realm = _realm_services(None)
            return _reject_dom(realm, "InvalidStateError", MSG_INACTIVE)
        return self._model_context._request_continuation_token(
            self._invocation_id, self)


@interface("ToolActivatedEvent", "Event")
class ToolActivatedEvent(Event):
    def __init__(self, event_type=MISSING, options=None, *_extra, **kw):
        event_type, options = event_constructor_arguments(
            "ToolActivatedEvent", event_type, options)
        super().__init__(event_type, options, **kw)
        init = event_init(options)
        self._tool_name = dom_string(init.get("toolName", ""))

    def get_toolName(self):
        return self._tool_name


@interface("ToolCancelEvent", "Event")
class ToolCancelEvent(Event):
    def __init__(self, event_type=MISSING, options=None, *_extra, **kw):
        event_type, options = event_constructor_arguments(
            "ToolCancelEvent", event_type, options)
        super().__init__(event_type, options, **kw)
        init = event_init(options)
        self._tool_name = dom_string(init.get("toolName", ""))

    def get_toolName(self):
        return self._tool_name


class _ToolRecord:
    __slots__ = (
        "tool_id", "name", "description", "title", "input_schema",
        "output_schema", "annotations", "execute", "exposed_origins",
        "document", "origin", "model_context",
    )

    def __init__(self, **values):
        for name in self.__slots__:
            setattr(self, name, values.get(name))


class _PendingExecution:
    def __init__(self, **values):
        self.done = False
        self.started = False
        self.activated = False
        self.is_resumed = False
        self.minted_token = None
        self.external_signal = None
        self.external_abort = None
        for name, value in values.items():
            setattr(self, name, value)


class _PendingResumption:
    def __init__(self, token, info, callback, resolve):
        self.token = token
        self.info = info
        self.callback = callback
        self.resolve = resolve
        self.resolved = False


class _IssuedToken:
    def __init__(self, token, model_context, document, invocation_id, tool_name):
        self.token = token
        self.model_context = model_context
        self.document = document
        self.invocation_id = invocation_id
        self.tool_name = tool_name
        self.redeemed = False


def _record_visible(caller_origin, record, from_origins=None):
    if record.origin == caller_origin:
        return True
    if record.origin == "null" or caller_origin == "null":
        return False
    if caller_origin not in record.exposed_origins:
        return False
    return from_origins is None or record.origin in from_origins


def complete_tool_resumption(document_or_context, token, input_arguments="{}",
                             tool_name=None, *, schedule=True):
    """Run the callback a page handed to ``resumeTool`` for *token*.

    This is the local stand-in for the browser host sending ``ResumeScriptTool``
    after a redemption.  *input_arguments* is the JSON object string (or a JS /
    Python object) the resumed step receives.
    """
    from .model_context import ModelContext

    if isinstance(document_or_context, ModelContext):
        model_context = document_or_context
    else:
        model_context = getattr(document_or_context, "__dict__", {}).get(
            "_model_context")
    if model_context is None:
        return False
    pending = model_context._pending_resumptions.pop(token, None)
    if pending is None:
        return False
    name = tool_name if tool_name is not None else pending.info.tool_name
    if schedule:
        model_context._realm().post_task(
            lambda: model_context._run_resumed_tool(
                pending, name, input_arguments))
    else:
        model_context._run_resumed_tool(pending, name, input_arguments)
    return True
