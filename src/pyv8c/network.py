"""HTTP 请求快照与响应。头部保留重复项，响应值保留原始字节。"""

from typing import NamedTuple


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
