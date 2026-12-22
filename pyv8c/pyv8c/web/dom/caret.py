"""The ``CaretPosition`` object ``document.caretPositionFromPoint`` returns."""

from pyv8c import pyv8

from ...idl import interface
from .nodes import Node
from .rect import DOMRect


@interface('CaretPosition', None)
class CaretPosition:
    def __init__(self, offset_node=None, offset=0, **_):
        self._offset_node = offset_node
        self._offset = int(offset)

    def get_offsetNode(self):
        return self._offset_node if self._offset_node is not None else pyv8.Null

    def get_offset(self):
        return self._offset

    def fn_getClientRect(self, *_extra):
        from .text_boxes import text_node_rect
        node = self._offset_node
        if node is None or getattr(node, 'nodeType', None) not in (Node.TEXT_NODE, Node.CDATA_SECTION_NODE,
                                                                   Node.COMMENT_NODE):
            return DOMRect(0, 0, 0, 0)
        rect = text_node_rect(node, self._offset, self._offset)
        return DOMRect(*rect) if rect is not None else DOMRect(0, 0, 0, 0)


def position_from_point(document, x, y):
    from .text_boxes import caret_from_point
    found = caret_from_point(document, x, y)
    if found is None:
        return None
    node, offset = found
    return CaretPosition(node, offset)


def range_from_point(document, x, y):
    from .text_boxes import caret_from_point
    from .range import Range
    found = caret_from_point(document, x, y)
    if found is None:
        return None
    node, offset = found
    rng = Range(document=document)
    rng._place(node, offset, node, offset)
    return rng
