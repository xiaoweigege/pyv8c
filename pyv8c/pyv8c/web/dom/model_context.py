"""``ModelContext``: WebMCP tools registered by a document.

The engine keeps the WebMCP surface locally: tools, invocations, events, abort
handling, continuation tokens and tool visibility across the frame tree all
follow Chromium.  A host can plug in through ``model_context_provider`` on the
services bundle (``redeem_continuation_token``, ``set_tools_ready``) and resume
a redemption later with :func:`complete_tool_resumption`.
"""

import uuid

from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import (
    MISSING,
    IdlArgumentError,
    callback_value,
    dictionary,
    dom_string,
    interface_value,
    is_nullish,
    missing_error,
    usv_string,
)
from ...foundation.error_policy import control_exceptions
from ..bom.abort import AbortController
from ..clone import js_helper
from ..page_errors import PageTypeError, dom_exception, js_error_value
from .events import Event, EventTarget, _install_handler_slots
from .model_context_support import (
    _TOKEN_RE,
    ModelContextToolInvocation,
    complete_tool_resumption,
    Tool,
    ToolActivatedEvent,
    ToolCancelEvent,
    INTERFACE,
    MSG_DATA,
    MSG_INACTIVE,
    MSG_NOT_FOUND,
    MSG_NOT_RUNNING,
    MSG_ONE_TOKEN,
    MSG_OPERATION,
    MSG_PERMISSION,
    MSG_RESUMED,
    MSG_TARGET_FRAME,
    MSG_TOKEN_FORMAT,
    MSG_TOKEN_REDEEM,
    MSG_WAIT_WARNING,
    _IssuedToken,
    _PendingExecution,
    _PendingResumption,
    _ToolRecord,
    _abort_reason,
    _annotations_member,
    _context,
    _document_origin,
    _execute_member,
    _frame_tree_documents,
    _is_active_document,
    _is_thenable,
    _js_helper,
    _notify_provider,
    _options_dictionary,
    _prefix,
    _provider,
    _realm_services,
    _record_visible,
    _reject_dom,
    _reject_error,
    _required_member,
    _schema_member,
    _secure_origin_list,
    _sequence_member,
    _signal_member,
    _stringify_value,
    _token_store,
    _unsubscribe,
    _valid_tool_name,
)

__all__ = [
    "ModelContext", "Tool", "ModelContextToolInvocation",
    "ToolActivatedEvent", "ToolCancelEvent", "complete_tool_resumption",
]


@interface("ModelContext", "EventTarget")
class ModelContext(EventTarget):
    """Tools registered by a document and accessible through its frame tree."""

    def __init__(self, document=None, services=None, *, _realm=None, **_):
        services = services if services is not None else getattr(
            document, "_services", _realm)
        super().__init__(services=services)
        self._document = document
        self._tools = {}
        self._pending_executions = {}
        self._pending_resumptions = {}
        self._waiting = set()
        self._warning_timer = None

    # --- common checks ---------------------------------------------------------

    def _service_bundle(self):
        return getattr(self._document, "_services", None)

    def _realm(self):
        return _realm_services(self._service_bundle())

    def _origin(self):
        return _document_origin(self._document)

    def _is_active(self):
        return _is_active_document(self._document)

    def _permission_ok(self):
        realm = self._realm()
        allowed = getattr(realm, "permission_allowed", None)
        return True if not callable(allowed) else bool(allowed("tools"))

    def _check_document(self, realm):
        if not self._is_active():
            return _reject_dom(realm, "InvalidStateError", MSG_INACTIVE)
        if not self._permission_ok():
            return _reject_dom(realm, "NotAllowedError", MSG_PERMISSION)
        return None

    def _find_by_name(self, name):
        for record in self._tools.values():
            if record.name == name:
                return record
        return None

    def _notify_tool_change(self):
        if self._document is None:
            return
        for document in _frame_tree_documents(self._document):
            mc = getattr(document, "__dict__", {}).get("_model_context")
            if mc is not None and mc._is_active():
                mc._dispatch_event(Event("toolchange", {"isTrusted": True}))

    def _dispatch_tool_event(self, event):
        if self._is_active():
            self._dispatch_event(event)

    def _dispatch_activated(self, tool_name):
        self._dispatch_tool_event(ToolActivatedEvent(
            "toolactivated", {"toolName": tool_name, "isTrusted": True}))

    def _dispatch_cancel(self, tool_name):
        self._dispatch_tool_event(ToolCancelEvent(
            "toolcancel", {"toolName": tool_name, "isTrusted": True}))

    # --- registerTool ----------------------------------------------------------

    def fn_registerTool(self, tool=MISSING, options=MISSING, *_extra):
        prefix = _prefix(INTERFACE, "registerTool")
        if tool is MISSING:
            raise missing_error(INTERFACE, "registerTool", 1, 0, constructor=False)
        if is_nullish(tool) or not isinstance(tool, (dict, pyv8.JSObject)):
            raise PageTypeError(
                prefix + "The provided value is not of type 'ModelContextTool'.")
        entries = dictionary(tool)
        name = dom_string(_required_member(entries, "name", "ModelContextTool", prefix))
        raw_title = entries.get("title", MISSING)
        title = "" if raw_title is MISSING or raw_title is pyv8.Undefined else usv_string(raw_title)
        description = dom_string(_required_member(
            entries, "description", "ModelContextTool", prefix))
        input_schema_value = _schema_member(entries, "inputSchema", prefix)
        output_schema_value = _schema_member(entries, "outputSchema", prefix)
        execute = _execute_member(entries, prefix)
        annotations = _annotations_member(entries, prefix)

        settings = _options_dictionary(
            options, "ModelContextRegisterToolOptions", INTERFACE, "registerTool")
        signal = _signal_member(settings, "ModelContextRegisterToolOptions", prefix)
        exposed_to = _sequence_member(
            settings, "exposedTo", "ModelContextRegisterToolOptions", prefix)

        realm = self._realm()
        rejected = self._check_document(realm)
        if rejected is not None:
            return rejected
        if self._find_by_name(name) is not None:
            return _reject_dom(realm, "InvalidStateError", "Duplicate tool name")
        if not _valid_tool_name(name):
            return _reject_dom(realm, "InvalidStateError", "Invalid tool name")
        if not description:
            return _reject_dom(realm, "InvalidStateError", "Description is required")

        input_schema = None
        if input_schema_value is not None:
            input_schema = _stringify_value(
                self._service_bundle(), input_schema_value, "input schema", prefix)
        output_schema = None
        if output_schema_value is not None:
            output_schema = _stringify_value(
                self._service_bundle(), output_schema_value, "output schema", prefix)

        if not self._is_active():
            return _reject_dom(realm, "InvalidStateError", MSG_INACTIVE)
        if self._find_by_name(name) is not None:
            return _reject_dom(realm, "InvalidStateError", "Duplicate tool name")

        promise, resolve, reject = realm.make_promise()
        if signal is not None and signal.get_aborted():
            reject(_abort_reason(signal))
            return promise

        try:
            exposed_origins = frozenset(
                _secure_origin_list(exposed_to, "exposedTo"))
        except BaseException as exc:  # noqa: BLE001 - a SecurityError rejects
            reject(js_error_value(exc))
            return promise

        tool_id = str(uuid.uuid4())
        record = _ToolRecord(
            tool_id=tool_id,
            name=name,
            description=description,
            title=title,
            input_schema=input_schema,
            output_schema=output_schema,
            annotations=annotations,
            execute=execute,
            exposed_origins=exposed_origins,
            document=self._document,
            origin=self._origin(),
            model_context=self,
        )
        self._tools[tool_id] = record
        state = {"settled": False, "aborted": False}

        def on_abort():
            self._tools.pop(tool_id, None)
            state["aborted"] = True
            if not state["settled"]:
                state["settled"] = True
                reject(_abort_reason(signal))
                if self._is_active():
                    self._notify_tool_change()
            elif self._is_active():
                self._notify_tool_change()

        if signal is not None:
            signal._subscribe(on_abort)

        def complete():
            if state["aborted"] or state["settled"]:
                return
            if tool_id not in self._tools:
                return
            state["settled"] = True
            if self._is_active():
                self._notify_tool_change()
            resolve(pyv8.Undefined)

        realm.post_task(complete)
        return promise

    # --- getTools --------------------------------------------------------------

    def fn_getTools(self, options=MISSING, *_extra):
        prefix = _prefix(INTERFACE, "getTools")
        settings = _options_dictionary(
            options, "ModelContextGetToolOptions", INTERFACE, "getTools")
        from_origins_raw = _sequence_member(
            settings, "fromOrigins", "ModelContextGetToolOptions", prefix)

        realm = self._realm()
        rejected = self._check_document(realm)
        if rejected is not None:
            return rejected
        try:
            from_origins = frozenset(
                _secure_origin_list(from_origins_raw, "fromOrigins"))
        except BaseException as exc:  # noqa: BLE001 - a SecurityError rejects
            return _reject_error(realm, exc)

        promise, resolve, reject = realm.make_promise()

        def deliver():
            if not self._is_active():
                reject(js_error_value(dom_exception("InvalidStateError", MSG_INACTIVE)))
                return
            caller_origin = self._origin()
            tools = []
            for document in _frame_tree_documents(self._document):
                mc = getattr(document, "__dict__", {}).get("_model_context")
                if mc is None or not mc._is_active():
                    continue
                for record in list(mc._tools.values()):
                    if not _record_visible(caller_origin, record, from_origins):
                        continue
                    snapshot = Tool(owner=mc, record=record, realm_services=realm)
                    if snapshot._input_schema is None or snapshot._output_schema is None:
                        continue
                    tools.append(snapshot)
            tools.sort(key=lambda item: item._name.encode("utf-16-be", "surrogatepass"))
            resolve(tools)

        realm.post_task(deliver)
        return promise

    # --- executeTool -----------------------------------------------------------

    def fn_executeTool(self, tool=MISSING, inputObject=MISSING, options=MISSING, *_extra):
        prefix = _prefix(INTERFACE, "executeTool")
        if tool is MISSING:
            raise missing_error(INTERFACE, "executeTool", 1, 0, constructor=False)
        tool = interface_value(tool, "Tool", INTERFACE, "executeTool", 1)
        if inputObject is MISSING or inputObject is pyv8.Undefined:
            input_object = None
        elif (is_nullish(inputObject) or not isinstance(
                inputObject, (dict, list, tuple, pyv8.JSObject))):
            raise PageTypeError(
                prefix + "parameter 2 is not of type 'object'.")
        else:
            input_object = inputObject
        settings = _options_dictionary(
            options, "ExecuteToolOptions", INTERFACE, "executeTool")
        signal = _signal_member(settings, "ExecuteToolOptions", prefix)

        realm = self._realm()
        rejected = self._check_document(realm)
        if rejected is not None:
            return rejected

        if input_object is None:
            input_arguments = "{}"
        else:
            input_arguments = _stringify_value(
                self._service_bundle(), input_object, "input object", prefix)

        promise, resolve, reject = realm.make_promise()
        owner = getattr(tool, "_owner", None)
        record = owner._tools.get(tool._tool_id) if owner is not None else None
        if record is None:
            reject(js_error_value(dom_exception("NotFoundError", MSG_NOT_FOUND)))
            return promise
        if not _is_active_document(record.document):
            reject(js_error_value(dom_exception("InvalidStateError", MSG_TARGET_FRAME)))
            return promise
        if not _record_visible(self._origin(), record, None):
            reject(js_error_value(dom_exception("NotFoundError", MSG_NOT_FOUND)))
            return promise
        if signal is not None and signal.get_aborted():
            reject(_abort_reason(signal))
            return promise

        invocation_id = str(uuid.uuid4())
        invocation = ModelContextToolInvocation(owner, invocation_id)
        controller = AbortController(services=record.document._services)
        pending = _PendingExecution(
            invocation_id=invocation_id,
            model_context=owner,
            tool_name=record.name,
            tool_id=record.tool_id,
            execute=record.execute,
            document=record.document,
            invocation=invocation,
            internal_controller=controller,
            external_signal=signal,
            caller_realm=realm,
            caller_resolve=resolve,
            caller_reject=reject,
        )
        owner._pending_executions[invocation_id] = pending

        if signal is not None:
            def on_external_abort():
                owner._cancel_by_external_signal(pending)
            pending.external_abort = on_external_abort
            signal._subscribe(on_external_abort)

        owner._realm().post_task(
            lambda: owner._start_execution(pending, input_arguments))
        return promise

    def _take_pending(self, pending):
        if pending.done:
            return False
        pending.done = True
        self._pending_executions.pop(pending.invocation_id, None)
        _unsubscribe(pending.external_signal, pending.external_abort)
        return True

    def _start_execution(self, pending, input_arguments):
        if pending.done:
            return
        if not self._is_active():
            self._finish_failure(pending, dom_exception("InvalidStateError", MSG_INACTIVE))
            return
        realm = self._realm()
        try:
            parsed = realm.parse_json(input_arguments)
        except BaseException:  # noqa: BLE001 - invalid JSON is a tool data error
            parsed = None
        valid_object = isinstance(parsed, pyv8.JSObject)
        pending.started = True
        if not valid_object:
            self._finish_failure(pending, dom_exception("DataError", MSG_DATA))
            pending.activated = True
            self._dispatch_activated(pending.tool_name)
            return

        context = getattr(realm, "v8_context", None) or _context(self._service_bundle())
        try:
            build_options = js_helper(
                context, "(signal, invocation) => ({signal, invocation})")
            callback_options = build_options(
                pending.internal_controller.get_signal(), pending.invocation)
        except BaseException as exc:  # noqa: BLE001 - a dead realm fails the call
            self._finish_failure(pending, exc)
            return

        result = None
        failed = False
        try:
            if callable(pending.execute):
                result = pending.execute(parsed, callback_options)
            else:
                result = pending.execute._invoke(pyv8.Undefined, parsed, callback_options)
        except control_exceptions():
            raise
        except BaseException:  # noqa: BLE001 - callback failure is OperationError
            failed = True

        if not pending.done:
            pending.activated = True
            self._dispatch_activated(pending.tool_name)
        if pending.is_resumed:
            if failed:
                self._take_pending(pending)
            elif _is_thenable(result):
                self._follow_resumed(pending, result)
            else:
                self._take_pending(pending)
            return
        if failed:
            self._finish_failure(pending, dom_exception("OperationError", MSG_OPERATION))
            return
        if _is_thenable(result):
            self._follow_execution(pending, result)
        else:
            self._complete_sync_result(pending, result)

    def _follow_execution(self, pending, result):
        realm = self._realm()

        def fulfilled(*args):
            value = args[0] if args else pyv8.Undefined
            if pending.done:
                return
            self._complete_sync_result(pending, value)

        def rejected(*_args):
            if pending.done:
                return
            self._finish_failure(pending, dom_exception("OperationError", MSG_OPERATION))

        try:
            result._get("then")._invoke(result, fulfilled, rejected)
        except control_exceptions():
            raise
        except BaseException:  # noqa: BLE001 - a hostile thenable fails the call
            self._finish_failure(pending, dom_exception("OperationError", MSG_OPERATION))

    def _follow_resumed(self, pending, result):
        def settle(*_args):
            self._take_pending(pending)
        try:
            result._get("then")._invoke(result, settle, settle)
        except control_exceptions():
            raise
        except BaseException:  # noqa: BLE001 - resumed errors are ignored here
            self._take_pending(pending)

    def _complete_sync_result(self, pending, value):
        if pending.done:
            return
        try:
            text = self._result_text(value)
        except BaseException:  # noqa: BLE001 - result conversion failure is OperationError
            self._finish_failure(pending, dom_exception("OperationError", MSG_OPERATION))
            return
        self._finish_success(pending, text)

    def _result_text(self, value):
        if isinstance(value, (pyv8.JSObject, dict, list, tuple)):
            services = self._service_bundle()
            result = _js_helper(
                services, "(value) => JSON.stringify(value)", value)
            if result is pyv8.Undefined or result is None:
                raise PageTypeError(MSG_OPERATION)
            if isinstance(result, (pyv8.JSObject, pyv8.JSValue)):
                result = result._to_string()
            text = str(result)
        elif value is pyv8.Undefined:
            text = "undefined"
        elif value is pyv8.Null or value is None:
            text = "null"
        elif isinstance(value, bool):
            text = "true" if value else "false"
        elif isinstance(value, str):
            text = value
        else:
            services = self._service_bundle()
            text = str(_js_helper(services, "(value) => String(value)", value))
        return text if text else "Operation succeeded"

    def _finish_success(self, pending, text):
        if not self._take_pending(pending):
            return
        resolve = pending.caller_resolve if not pending.is_resumed else None
        if resolve is not None:
            try:
                resolve(text)
            except RuntimeError:
                pass
        _notify_provider(self._service_bundle(), "on_resumed_result", pending, text, None) \
            if pending.is_resumed else None

    def _finish_failure(self, pending, error):
        if not self._take_pending(pending):
            return
        if pending.is_resumed:
            _notify_provider(self._service_bundle(), "on_resumed_result",
                             pending, None, js_error_value(error))
            return
        try:
            pending.caller_reject(js_error_value(error))
        except RuntimeError:
            pass

    def _cancel_by_external_signal(self, pending):
        if pending.done:
            return
        signal = pending.external_signal
        reason = _abort_reason(signal) if signal is not None else dom_exception(
            "AbortError", "signal is aborted without reason")
        self._take_pending(pending)
        if not pending.is_resumed and pending.caller_reject is not None:
            try:
                pending.caller_reject(reason)
            except RuntimeError:
                pass
        try:
            pending.internal_controller.get_signal()._abort()
        except Exception:  # noqa: BLE001 - aborting a finished callback is safe
            pass
        if pending.activated:
            self._dispatch_cancel(pending.tool_name)

    # --- continuation tokens ---------------------------------------------------

    def _request_continuation_token(self, invocation_id, invocation):
        realm = self._realm()
        if not self._is_active():
            return _reject_dom(realm, "InvalidStateError", MSG_INACTIVE)
        pending = self._pending_executions.get(invocation_id)
        if pending is None or pending.invocation is not invocation:
            return _reject_dom(realm, "InvalidStateError", MSG_NOT_RUNNING)
        if pending.is_resumed:
            return _reject_dom(realm, "InvalidStateError", MSG_RESUMED)
        if invocation._did_request_token:
            return _reject_dom(realm, "InvalidStateError", MSG_ONE_TOKEN)
        invocation._did_request_token = True
        token = str(uuid.uuid4())
        info = _IssuedToken(token, self, self._document, invocation_id,
                            pending.tool_name)
        _token_store(self._document)[token] = info
        pending.minted_token = token
        promise, resolve, _reject_fn = realm.make_promise()
        resolve(token)
        return promise

    def fn_resumeTool(self, token=MISSING, callback=MISSING, *_extra):
        prefix = _prefix(INTERFACE, "resumeTool")
        if token is MISSING:
            present = 0 if callback is MISSING else 1
            raise missing_error(INTERFACE, "resumeTool", 2, present, constructor=False)
        if callback is MISSING:
            raise missing_error(INTERFACE, "resumeTool", 2, 1, constructor=False)
        token = dom_string(token)
        try:
            callback = callback_value(callback)
        except (IdlArgumentError, PageTypeError) as exc:
            raise PageTypeError(prefix + "The given value is not a function.") from exc

        realm = self._realm()
        rejected = self._check_document(realm)
        if rejected is not None:
            return rejected
        if (_TOKEN_RE.fullmatch(token) is None
                or token in self._pending_resumptions):
            return _reject_dom(realm, "InvalidAccessError", MSG_TOKEN_FORMAT)

        promise, resolve, _reject_fn = realm.make_promise()
        store = _token_store(self._document)
        info = store.get(token)
        if (info is None or info.redeemed
                or not _is_active_document(info.document)):
            return _reject_dom(realm, "InvalidAccessError", MSG_TOKEN_REDEEM)

        provider = _provider(self._service_bundle())
        redeem = getattr(provider, "redeem_continuation_token", None) \
            if provider is not None else None
        resume_spec = None
        if callable(redeem):
            try:
                outcome = redeem(token)
            except control_exceptions():
                raise
            except BaseException:  # noqa: BLE001 - refusal rejects the promise
                return _reject_dom(realm, "InvalidAccessError", MSG_TOKEN_REDEEM)
            if outcome is False:
                return _reject_dom(realm, "InvalidAccessError", MSG_TOKEN_REDEEM)
            if isinstance(outcome, dict):
                resume_spec = outcome
        info.redeemed = True
        pending = _PendingResumption(token, info, callback, resolve)
        self._pending_resumptions[token] = pending

        def finish_redeem():
            if pending.resolved or token not in self._pending_resumptions:
                return
            pending.resolved = True
            try:
                resolve(pyv8.Undefined)
            except RuntimeError:
                self._pending_resumptions.pop(token, None)
                return
            if resume_spec is not None and "input_arguments" in resume_spec:
                complete_tool_resumption(
                    self, token,
                    resume_spec.get("input_arguments", "{}"),
                    resume_spec.get("tool_name"))

        realm.post_task(finish_redeem)
        return promise

    def _run_resumed_tool(self, pending_resumption, tool_name, input_arguments):
        if not self._is_active():
            return
        if not isinstance(input_arguments, str):
            try:
                input_arguments = _stringify_value(
                    self._service_bundle(), input_arguments, "input object",
                    _prefix(INTERFACE, "resumeTool"))
            except BaseException:  # noqa: BLE001
                input_arguments = "null"
        realm = self._realm()
        try:
            parsed = realm.parse_json(input_arguments)
        except BaseException:  # noqa: BLE001
            parsed = None
        valid_object = isinstance(parsed, pyv8.JSObject)
        callback = pending_resumption.callback
        invocation_id = str(uuid.uuid4())
        invocation = ModelContextToolInvocation(self, invocation_id)
        controller = AbortController(services=self._service_bundle())
        pending = _PendingExecution(
            invocation_id=invocation_id,
            model_context=self,
            tool_name=tool_name,
            tool_id=None,
            execute=callback,
            document=self._document,
            invocation=invocation,
            internal_controller=controller,
            is_resumed=True,
            activated=True,
        )
        self._pending_executions[invocation_id] = pending
        if not valid_object:
            self._take_pending(pending)
            self._dispatch_activated(tool_name)
            return

        context = getattr(realm, "v8_context", None) or _context(self._service_bundle())
        try:
            build_options = js_helper(
                context, "(signal, invocation) => ({signal, invocation})")
            callback_options = build_options(
                controller.get_signal(), invocation)
        except BaseException:  # noqa: BLE001
            self._take_pending(pending)
            self._dispatch_activated(tool_name)
            return
        result = None
        failed = False
        try:
            if callable(callback):
                result = callback(parsed, callback_options)
            else:
                result = callback._invoke(pyv8.Undefined, parsed, callback_options)
        except control_exceptions():
            raise
        except BaseException:  # noqa: BLE001
            failed = True
        self._dispatch_activated(tool_name)
        if failed:
            self._take_pending(pending)
        elif _is_thenable(result):
            self._follow_resumed(pending, result)
        else:
            self._take_pending(pending)

    # --- waitForToolsUntil -----------------------------------------------------

    def fn_waitForToolsUntil(self, promise=MISSING, *_extra):
        prefix = _prefix(INTERFACE, "waitForToolsUntil")
        if promise is MISSING:
            raise missing_error(INTERFACE, "waitForToolsUntil", 1, 0, constructor=False)
        if not isinstance(promise, pyv8.JSPromise):
            if isinstance(promise, (pyv8.JSObject, dict, list)):
                try:
                    promise = _js_helper(
                        self._service_bundle(), "(value) => Promise.resolve(value)",
                        promise)
                except Exception:  # noqa: BLE001
                    raise PageTypeError(
                        prefix + "Failed to convert value to 'Promise'.") from None
            else:
                raise PageTypeError(prefix + "Failed to convert value to 'Promise'.")
        if not isinstance(promise, pyv8.JSPromise):
            promise = _js_helper(
                self._service_bundle(), "(value) => Promise.resolve(value)", promise)

        if not self._is_active():
            raise dom_exception("InvalidStateError", MSG_INACTIVE)
        if not self._permission_ok():
            raise dom_exception("NotAllowedError", MSG_PERMISSION)

        key = object()
        first = not self._waiting
        self._waiting.add(key)
        if first:
            _notify_provider(self._service_bundle(), "set_tools_ready", False)
            schedule = getattr(self._service_bundle().task_services, "schedule", None)
            if callable(schedule):
                self._warning_timer = schedule(
                    self._warn_tools_not_ready, 10.0, repeat=False)

        def settle(*_args):
            if key not in self._waiting:
                return
            self._waiting.discard(key)
            if self._waiting:
                return
            if self._warning_timer is not None:
                tasks = getattr(self._service_bundle(), "task_services", None)
                cancel_fn = getattr(tasks, "cancel", None)
                if callable(cancel_fn):
                    try:
                        cancel_fn(self._warning_timer)
                    except Exception:  # noqa: BLE001 - a fired timer needs no cancel
                        pass
                self._warning_timer = None
            if self._is_active():
                _notify_provider(self._service_bundle(), "set_tools_ready", True)

        try:
            promise._get("then")._invoke(promise, settle, settle)
        except control_exceptions():
            raise
        except BaseException:
            self._waiting.discard(key)
            raise
        return pyv8.Undefined

    def _warn_tools_not_ready(self):
        if not self._waiting or not self._is_active():
            return
        logger.warning(MSG_WAIT_WARNING)


_install_handler_slots(
    ModelContext, ("ontoolchange", "ontoolactivated", "ontoolcancel"))
