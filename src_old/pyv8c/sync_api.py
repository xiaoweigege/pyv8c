"""同步入口，与包根目录共用原生类型。"""

from ._pyv8c import Browser, Page, Profile

__all__ = ["Browser", "Profile", "Page"]
