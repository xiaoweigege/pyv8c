"""Python entry to the isolated binding runtime."""

import atexit as _atexit
import os as _os
from pathlib import Path as _Path

_package = _Path(__file__).resolve().parent
with _os.add_dll_directory(str(_package)):
    from . import _pyv8c as _native
    from ._pyv8c import NativeError
    from .logging import LogBackpressureError, LogConfig, LogError, LogReceipt, Logs, LogStats
    from .network import CipherSuites, Request, Response, TLSOptions, Transport
    from .operation import OperationHandle
    from .sync_api import Browser, Page, Profile, _shutdown
    from .trace import TraceBatch, TraceConfig, TraceEvent, TraceGroup, TraceReport
    from .web_api_overrides import WebAPIOverrides

_native.initialize(str(_package))
_atexit.register(_shutdown)
__all__ = [
    "OperationHandle",
    "Browser",
    "Profile",
    "Page",
    "NativeError",
    "WebAPIOverrides",
    "Request",
    "Response",
    "Transport",
    "TLSOptions",
    "CipherSuites",
    "TraceBatch",
    "TraceConfig",
    "TraceEvent",
    "TraceGroup",
    "TraceReport",
    "LogConfig",
    "LogError",
    "LogBackpressureError",
    "LogReceipt",
    "LogStats",
    "Logs",
]
