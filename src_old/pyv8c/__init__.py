import os as _os
from pathlib import Path as _Path

# Keep the handle alive so Windows can load this package's matching native DLLs.
_dll_directory_handle = _os.add_dll_directory(str(_Path(__file__).resolve().parent))
from ._pyv8c import Browser, NativeError, OperationHandle, Page, Profile
from .network import Request, Response
from .web_api_overrides import WebAPIOverrides

__all__ = [
    "Request",
    "Response",
    "Browser",
    "Profile",
    "Page",
    "OperationHandle",
    "NativeError",
    "WebAPIOverrides",
]
