"""The document selection returned by ``Document.getSelection()``.

The challenge battery reads ``getSelection()`` on an iframe document and expects a
live Selection object; a full selection model is not needed to answer the empty
state Chrome reports before any range is added.
"""
from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import MISSING, interface_value, missing_error
from ..page_errors import InvalidStateError, dom_exception


@interface("Selection", None)
class Selection:
    """An empty selection owned by one document or shadow root."""

    def __init__(self, document=None, **_):
        self._document = document
        self._ranges = []

    def get_anchorNode(self): return pyv8.Null
    def get_anchorOffset(self): return 0
    def get_focusNode(self): return pyv8.Null
    def get_focusOffset(self): return 0
    def get_isCollapsed(self): return True
    def get_rangeCount(self): return len(self._ranges)
    def get_type(self): return "None"
    def get_direction(self): return "none"
    def get_baseNode(self): return pyv8.Null
    def get_baseOffset(self): return 0
    def get_extentNode(self): return pyv8.Null
    def get_extentOffset(self): return 0

    def fn_getRangeAt(self, index=MISSING, *_extra):
        if index is MISSING:
            raise missing_error("Selection", "getRangeAt", 1, 0, constructor=False)
        raise dom_exception(
            "IndexSizeError",
            f"Failed to execute 'getRangeAt' on 'Selection': {index} is not a valid index.")

    def fn_addRange(self, range=MISSING, *_extra):
        if range is MISSING:
            raise missing_error("Selection", "addRange", 1, 0, constructor=False)
        range = interface_value(range, "Range", "Selection", "addRange", 1, nullable=False)
        self._ranges.append(range)

    def fn_removeRange(self, range=MISSING, *_extra):
        if range is MISSING:
            raise missing_error("Selection", "removeRange", 1, 0, constructor=False)
        self._ranges.clear()

    def fn_removeAllRanges(self, *_extra):
        self._ranges.clear()

    def fn_empty(self, *_extra):
        self._ranges.clear()

    def _require_range(self, method):
        if not self._ranges:
            raise InvalidStateError(
                f"Failed to execute '{method}' on 'Selection': there is no selection.")

    def fn_collapseToEnd(self, *_extra):
        self._require_range("collapseToEnd")

    def fn_collapseToStart(self, *_extra):
        self._require_range("collapseToStart")

    def fn_containsNode(self, node=MISSING, allow_partial=False, *_extra):
        if node is MISSING:
            raise missing_error("Selection", "containsNode", 1, 0, constructor=False)
        interface_value(node, "Node", "Selection", "containsNode", 1, nullable=False)
        return False

    def fn_deleteFromDocument(self, *_extra):
        self._ranges.clear()

    def fn_toString(self, *_extra): return ""
