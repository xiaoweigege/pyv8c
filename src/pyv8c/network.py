"""HTTP request and response snapshots. Duplicate headers are preserved."""

from collections.abc import Callable
from typing import NamedTuple, TypedDict


class Request(NamedTuple):
    url: str
    method: str
    headers: tuple[tuple[str, str], ...]
    body: bytes


class Response(NamedTuple):
    status: int
    body: bytes = b""
    headers: tuple[tuple[str, bytes], ...] = ()
    url: str = ""


type Hook = Callable[[Request], Response | None]


class RequestOptions(TypedDict, total=False):
    method: str
    headers: list[tuple[str, str]] | None
    body: bytes | None
    credentials: str
    cors_origin: str | None
    timeout: float


def _bind(callback: Hook | None):
    if callback is None:
        return None
    if not callable(callback):
        raise TypeError("Expected a callable HTTP hook")

    def run(url, method, headers, body):
        value = callback(Request(url, method, tuple(headers), bytes(body)))
        if value is not None and not isinstance(value, Response):
            raise TypeError("Expected Response or None from HTTP hook")
        return value

    return run
