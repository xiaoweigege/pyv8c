"""``DeviceBoundSessionRegistrationObserver``: device-bound session registrations.

This engine has no network layer that stores device-bound sessions yet.  The observer
lifecycle is complete, and a window-level source hook lets a future session store push
existing and newly registered sessions to active observers.  With no store, the initial
snapshot is empty and the callback is never called.
"""

from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import (
    MISSING,
    abort_signal,
    callback_value,
    dictionary,
    missing_error,
)
from ...foundation.error_policy import control_exceptions
from ...foundation.realm import post_or_call
from ..page_errors import PageTypeError, dom_exception


def _current_context(services):
    document_services = getattr(services, "document_services", None)
    window = getattr(document_services, "window", None)
    document = getattr(document_services, "document", None)
    if window is None or document is None or getattr(document, "_browsing_window", lambda: None)() is not window:
        return None, None, None
    return document_services, window, document


def _is_opaque_origin(services):
    origin = getattr(getattr(services, "realm_services", None), "origin", None)
    return not (isinstance(origin, tuple) and origin and origin[0] != "opaque")


def _observers_for(window):
    observers = getattr(window, "_device_bound_session_observers", None)
    if observers is None:
        observers = []
        window._device_bound_session_observers = observers
    return observers


def _provider_for(window):
    services = getattr(window, "_services", None)
    for owner in (getattr(services, "context_services", None),
                  getattr(services, "document_services", None), services):
        provider = getattr(owner, "device_bound_sessions", None)
        if provider is not None:
            return provider
    return getattr(window, "_device_bound_session_provider", None)


def _session_record(value):
    """One ordinary JS-facing ``DeviceBoundSession`` dictionary."""
    if isinstance(value, dict):
        session_id = value.get("sessionId", "")
        refresh_url = value.get("refreshURL", "")
        creation_time = value.get("creationTime", 0.0)
    else:
        session_id = getattr(value, "session_id", getattr(value, "sessionId", ""))
        refresh_url = getattr(value, "refresh_url", getattr(value, "refreshURL", ""))
        creation_time = getattr(value, "creation_time", getattr(value, "creationTime", 0.0))
    return {
        "sessionId": str(session_id),
        "refreshURL": str(refresh_url),
        "creationTime": float(creation_time),
    }


@interface("DeviceBoundSessionRegistrationObserver", None)
class DeviceBoundSessionRegistrationObserver:
    """Reports the device-bound sessions a document can see."""

    def __init__(self, callback=MISSING, options=None, *, services=pyv8.Undefined,
                 _realm=None, **_):
        if callback is MISSING:
            raise missing_error("DeviceBoundSessionRegistrationObserver",
                                "DeviceBoundSessionRegistrationObserver", 1, 0,
                                constructor=True)
        try:
            callback = callback_value(callback)
        except Exception:
            raise PageTypeError(
                "Failed to construct 'DeviceBoundSessionRegistrationObserver': "
                "parameter 1 is not of type 'Function'.") from None
        self._services = services if services is not pyv8.Undefined else _realm
        _document_services, window, document = _current_context(self._services)
        if window is None:
            raise dom_exception("InvalidStateError", "No execution context.")
        if _is_opaque_origin(self._services):
            raise dom_exception(
                "SecurityError",
                "Device bound sessions are not available to an opaque origin.",
            )
        if options is None or options is pyv8.Undefined or options is pyv8.Null:
            settings = {}
        elif isinstance(options, (dict, pyv8.JSObject)):
            settings = dictionary(options)
        else:
            raise PageTypeError(
                "Failed to construct 'DeviceBoundSessionRegistrationObserver': "
                "The provided value is not of type "
                "'DeviceBoundSessionRegistrationObserverOptions'.")
        try:
            signal = abort_signal(settings.get("signal"))
        except Exception:
            raise PageTypeError(
                "Failed to construct 'DeviceBoundSessionRegistrationObserver': "
                "Failed to read the 'signal' property from "
                "'DeviceBoundSessionRegistrationObserverOptions': Failed to convert "
                "value to 'AbortSignal'.") from None
        self._window = window
        self._document = document
        self._callback = callback
        self._signal = signal
        self._observing = False
        self._snapshot_delivered = False
        self._pre_snapshot = []
        if signal is not None:
            if signal.get_aborted():
                self._callback = None
            else:
                signal._subscribe(self._on_abort)

    def _is_active(self):
        window = self._window
        if window is None:
            return False
        document = self._document
        browsing = getattr(document, "_browsing_window", lambda: None)()
        return browsing is window and self._callback is not None

    def fn_observe(self, *_extra):
        if not self._is_active() or self._observing:
            return None
        self._observing = True
        self._snapshot_delivered = False
        self._pre_snapshot = []
        observers = _observers_for(self._window)
        if self not in observers:
            observers.append(self)
        provider = _provider_for(self._window)
        if provider is not None:
            subscribe = getattr(provider, "subscribe", None)
            if callable(subscribe):
                subscribe(self)
            snapshot = getattr(provider, "snapshot", None)
            if callable(snapshot):
                sessions = [_session_record(item) for item in snapshot() or ()]
                if sessions:
                    post_or_call(self._services, self._deliver_snapshot, sessions)
                else:
                    self._snapshot_delivered = True
                    self._notify_provider_snapshot_done()
            else:
                self._snapshot_delivered = True
                self._notify_provider_snapshot_done()
        else:
            self._snapshot_delivered = True
        return None

    def _deliver_snapshot(self, sessions):
        if not self._is_active() or not self._observing:
            return
        self._snapshot_delivered = True
        merged = []
        seen = set()
        for session in list(sessions) + self._pre_snapshot:
            session_id = session.get("sessionId")
            if session_id not in seen:
                seen.add(session_id)
                merged.append(session)
        self._pre_snapshot = []
        if merged:
            self._invoke(merged)
        self._notify_provider_snapshot_done()

    def _notify_provider_snapshot_done(self):
        provider = _provider_for(self._window)
        done = getattr(provider, "snapshot_delivered", None) if provider is not None else None
        if callable(done):
            done(self)

    def _push(self, session):
        if not self._is_active() or not self._observing:
            return
        record = _session_record(session)
        if not self._snapshot_delivered:
            self._pre_snapshot.append(record)
            return
        post_or_call(self._services, self._invoke, [record])

    def _invoke(self, sessions):
        if not self._is_active():
            return
        realm = getattr(self._services, "realm_services", None)
        try:
            self._callback(sessions, self)
        except control_exceptions():
            raise
        except BaseException as exc:  # noqa: BLE001 - a page callback is reported, not propagated
            report = getattr(realm, "report_exception", None)
            if report is not None:
                report(exc)
            else:
                raise

    def fn_disconnect(self, *_extra):
        self._stop_observing()
        return None

    def _on_abort(self):
        self._callback = None
        self._stop_observing()

    def _stop_observing(self):
        if not self._observing:
            return
        self._observing = False
        self._pre_snapshot = []
        window = self._window
        if window is not None:
            observers = getattr(window, "_device_bound_session_observers", None)
            if observers and self in observers:
                observers.remove(self)
            provider = _provider_for(window)
            unsubscribe = getattr(provider, "unsubscribe", None) if provider is not None else None
            if callable(unsubscribe):
                unsubscribe(self)


def notify_device_bound_session_registered(window, session):
    """A session source's entry point: report one newly registered session."""
    if window is None:
        return False
    observers = list(getattr(window, "_device_bound_session_observers", ()) or ())
    delivered = False
    for observer in observers:
        if observer._observing and observer._is_active():
            observer._push(session)
            delivered = True
    return delivered


__all__ = ["DeviceBoundSessionRegistrationObserver",
           "notify_device_bound_session_registered"]
