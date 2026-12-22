"""The minimum Range surface CreepJS and ``document.createRange()`` actually call.

Geometry is the element's existing border box. This module does not build line
boxes, and the other Range mutators stay stubs.
"""
from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import MISSING, integer, interface_value, missing_error
from ..page_errors import dom_exception
import weakref

from .nodes import Node
from .rect import DOMRect, DOMRectList
from .utils import is_element


def _node_document(node):
    if node is None:
        return None
    if getattr(node, "nodeType", None) == Node.DOCUMENT_NODE:
        return node
    return getattr(node, "ownerDocument", None)


def _live_ranges(node):
    """Every registered Range in *node*'s document, pruning dead references."""
    document = _node_document(node)
    if document is None:
        return ()
    refs = getattr(document, "__dict__", {}).get("_live_ranges")
    if not refs:
        return ()
    alive = [rng for rng in (ref() for ref in refs) if rng is not None]
    if len(alive) != len(refs):
        document._live_ranges = [weakref.ref(rng) for rng in alive]
    return alive


def _register_range(rng, document):
    if document is None:
        return
    refs = getattr(document, "__dict__", {}).get("_live_ranges")
    if refs is None:
        refs = document._live_ranges = []
    refs.append(weakref.ref(rng))


def adjust_replace_data(node, offset, count, new_length):
    """Move live boundaries in *node* after replacing ``[offset, offset + count)``.

    *new_length* is the node's length after the replacement; boundaries inside the
    replaced span collapse to *offset*, later ones shift by the length delta.
    """
    ranges = _live_ranges(node)
    if not ranges:
        return
    delta = new_length - len(node.nodeValue or "")
    for rng in ranges:
        for container_attr, offset_attr in (("_start_node", "_start_offset"), ("_end_node", "_end_offset")):
            if getattr(rng, container_attr, None) is not node:
                continue
            value = getattr(rng, offset_attr, 0)
            if value > offset:
                if value <= offset + count:
                    setattr(rng, offset_attr, offset)
                elif delta:
                    setattr(rng, offset_attr, value + delta)


def adjust_split_text(node, offset, new_node):
    """Live boundaries past *offset* follow the tail into *new_node*."""
    for rng in _live_ranges(node):
        for container_attr, offset_attr in (("_start_node", "_start_offset"), ("_end_node", "_end_offset")):
            if getattr(rng, container_attr, None) is node:
                value = getattr(rng, offset_attr, 0)
                if value > offset:
                    setattr(rng, container_attr, new_node)
                    setattr(rng, offset_attr, value - offset)


def adjust_removal(node):
    """Redirect ranges inside a detached subtree and close the gap in its parent."""
    parent = getattr(node, "parentNode", None)
    if parent is None:
        return
    try:
        index = parent._children.index(node)
    except (AttributeError, ValueError):
        return
    ranges = _live_ranges(node)
    if not ranges:
        return
    removed = {node}
    stack = list(getattr(node, "_children", ()) or ())
    while stack:
        current = stack.pop()
        removed.add(current)
        stack.extend(getattr(current, "_children", ()) or ())
    for rng in ranges:
        for container_attr, offset_attr in (("_start_node", "_start_offset"), ("_end_node", "_end_offset")):
            container = getattr(rng, container_attr, None)
            if container in removed:
                setattr(rng, container_attr, parent)
                setattr(rng, offset_attr, index)
            elif container is parent:
                value = getattr(rng, offset_attr, 0)
                if value > index:
                    setattr(rng, offset_attr, value - 1)


def adjust_insertion(parent, index):
    """Open a slot at *index* for ranges whose container is *parent*."""
    if index is None:
        return
    for rng in _live_ranges(parent):
        for container_attr, offset_attr in (("_start_node", "_start_offset"), ("_end_node", "_end_offset")):
            if getattr(rng, container_attr, None) is parent:
                value = getattr(rng, offset_attr, 0)
                if value > index:
                    setattr(rng, offset_attr, value + 1)


def adjust_normalize_merge(previous, node, previous_length):
    """Boundaries in a merged Text node move to the surviving previous sibling."""
    for rng in _live_ranges(node):
        for container_attr, offset_attr in (("_start_node", "_start_offset"), ("_end_node", "_end_offset")):
            if getattr(rng, container_attr, None) is node:
                setattr(rng, container_attr, previous)
                setattr(rng, offset_attr, getattr(rng, offset_attr, 0) + previous_length)


def _boundary_length(node):
    if node.nodeType in (Node.DOCUMENT_NODE, Node.DOCUMENT_FRAGMENT_NODE, Node.ELEMENT_NODE):
        return len(node._children)
    if node.nodeType in (Node.TEXT_NODE, Node.COMMENT_NODE,
                         Node.PROCESSING_INSTRUCTION_NODE, Node.CDATA_SECTION_NODE):
        return len(getattr(node, "nodeValue", "") or "")
    return 0


def _boundary_point(node, offset, method, position):
    if not isinstance(node, Node):
        from ..page_errors import PageTypeError
        raise PageTypeError(
            f"Failed to execute '{method}' on 'Range': parameter {position} is not of type 'Node'.")
    offset = integer(offset)
    if offset < 0 or offset > _boundary_length(node):
        if node.nodeType in (Node.TEXT_NODE, Node.COMMENT_NODE,
                             Node.PROCESSING_INSTRUCTION_NODE, Node.CDATA_SECTION_NODE):
            detail = f"The offset {offset} is larger than the node's length ({_boundary_length(node)})."
        else:
            detail = f"There is no child at offset {offset}."
        raise dom_exception(
            "IndexSizeError",
            f"Failed to execute '{method}' on 'Range': {detail}")
    return node, offset


def _point_order(node_a, offset_a, node_b, offset_b):
    """-1 when point A precedes B, 1 when it follows, 0 when equal, None across roots."""
    if node_a is node_b:
        return (offset_a > offset_b) - (offset_a < offset_b)
    if node_a.root_node() is not node_b.root_node():
        return None
    ancestors_a = list(node_a._ancestors())
    ancestors_b = list(node_b._ancestors())
    if node_a in ancestors_b:
        return -1
    if node_b in ancestors_a:
        return 1
    common = next(node for node in ancestors_a if node in ancestors_b)
    child_a = ancestors_a[ancestors_a.index(common) - 1]
    child_b = ancestors_b[ancestors_b.index(common) - 1]
    siblings = common._children
    return -1 if siblings.index(child_a) < siblings.index(child_b) else 1


def _invalid_node(detail):
    raise dom_exception(
        "InvalidNodeTypeError",
        f"Failed to execute 'selectNode' on 'Range': {detail}",
    )


@interface("AbstractRange", None)
class AbstractRange:
    """Boundary storage shared with the StaticRange stub.

    The stub constructor does not call this, so every getter tolerates a missing
    boundary and returns null rather than raising.
    """

    def __init__(self, *_extra, document=None, **_):
        self._document = document
        self._start_node = document
        self._start_offset = 0
        self._end_node = document
        self._end_offset = 0

    def _node(self, edge):
        return getattr(self, f"_{edge}_node", None)

    def _offset(self, edge):
        return getattr(self, f"_{edge}_offset", 0)

    def _place(self, start_node, start_offset, end_node, end_offset):
        self._start_node = start_node
        self._start_offset = start_offset
        self._end_node = end_node
        self._end_offset = end_offset

    def get_startContainer(self):
        node = self._node("start")
        return node if node is not None else pyv8.Null

    def get_endContainer(self):
        node = self._node("end")
        return node if node is not None else pyv8.Null

    def get_startOffset(self):
        return self._offset("start")

    def get_endOffset(self):
        return self._offset("end")

    def get_collapsed(self):
        return (self._node("start") is self._node("end")
                and self._offset("start") == self._offset("end"))


@interface("NodeRange", "AbstractRange")
class NodeRange(AbstractRange):
    """The IDL parent between AbstractRange and Range. It adds no behaviour."""


@interface("Range", "NodeRange")
class Range(NodeRange):
    def __init__(self, *_extra, _realm=None, document=None, **_):
        if document is None and _realm is not None:
            document = getattr(_realm, "document", None)
        super().__init__(document=document)
        _register_range(self, document)

    def fn_setStart(self, node=MISSING, offset=MISSING, *_extra):
        if node is MISSING:
            raise missing_error("Range", "setStart", 2, 0, constructor=False)
        if offset is MISSING:
            raise missing_error("Range", "setStart", 2, 1, constructor=False)
        node, offset = _boundary_point(node, offset, "setStart", 1)
        start = self._node("start")
        end = self._node("end")
        if start is None or node.root_node() is not start.root_node():
            self._place(node, offset, node, offset)
            return
        order = _point_order(node, offset, end, self._offset("end"))
        if order is not None and order > 0:
            self._place(node, offset, node, offset)
        else:
            self._place(node, offset, end, self._offset("end"))

    def fn_setEnd(self, node=MISSING, offset=MISSING, *_extra):
        if node is MISSING:
            raise missing_error("Range", "setEnd", 2, 0, constructor=False)
        if offset is MISSING:
            raise missing_error("Range", "setEnd", 2, 1, constructor=False)
        node, offset = _boundary_point(node, offset, "setEnd", 1)
        start = self._node("start")
        end = self._node("end")
        if start is None or node.root_node() is not start.root_node():
            self._place(node, offset, node, offset)
            return
        order = _point_order(node, offset, start, self._offset("start"))
        if order is not None and order < 0:
            self._place(node, offset, node, offset)
        else:
            self._place(start, self._offset("start"), node, offset)

    def fn_toString(self, *_extra):
        start, end = self._node("start"), self._node("end")
        if start is None or end is None:
            return ""
        so, eo = self._offset("start"), self._offset("end")
        chunks = []
        root = start.root_node()
        stack = [root]
        while stack:
            node = stack.pop()
            stack.extend(reversed(getattr(node, "_children", ()) or ()))
            if node.nodeType not in (Node.TEXT_NODE, Node.CDATA_SECTION_NODE):
                continue
            data = node.nodeValue or ""
            lo = so if node is start else 0
            hi = eo if node is end else len(data)
            if lo >= hi:
                continue
            if _point_order(node, hi, start, so) is not None and _point_order(node, hi, start, so) <= 0:
                continue
            if _point_order(node, lo, end, eo) is not None and _point_order(node, lo, end, eo) >= 0:
                continue
            if node is start and start.nodeType not in (Node.TEXT_NODE, Node.CDATA_SECTION_NODE):
                continue
            chunks.append(data[lo:hi])
        return "".join(chunks)

    def fn_selectNode(self, node=MISSING, *_extra):
        if node is MISSING:
            raise missing_error("Range", "selectNode", 1, 0, constructor=False)
        node = interface_value(node, "Node", "Range", "selectNode", 1)
        if getattr(node, "nodeType", None) == Node.DOCUMENT_TYPE_NODE:
            _invalid_node("the given Node is a DocumentType Node.")
        parent = getattr(node, "parentNode", None)
        if parent is None:
            _invalid_node("the given Node has no parent.")
        try:
            index = parent._children.index(node)
        except (AttributeError, ValueError):
            _invalid_node("the given Node has no parent.")
        self._place(parent, index, parent, index + 1)

    def _selected_children(self):
        start = self._node("start")
        if start is None or start is not self._node("end"):
            return ()
        children = getattr(start, "_children", None)
        if children is None:
            return ()
        begin = self._offset("start")
        finish = self._offset("end")
        if finish < begin:
            begin, finish = finish, begin
        count = len(children)
        begin = max(0, begin)
        finish = min(count, finish)
        return tuple(children[index] for index in range(begin, finish))

    def fn_selectNodeContents(self, node=MISSING, *_extra):
        if node is MISSING:
            raise missing_error("Range", "selectNodeContents", 1, 0, constructor=False)
        node = interface_value(node, "Node", "Range", "selectNodeContents", 1)
        if getattr(node, "nodeType", None) == Node.DOCUMENT_TYPE_NODE:
            raise dom_exception(
                "InvalidNodeTypeError",
                "Failed to execute 'selectNodeContents' on 'Range': the given Node is a DocumentType Node.")
        if getattr(node, "nodeType", None) in (Node.TEXT_NODE, Node.COMMENT_NODE,
                                                Node.PROCESSING_INSTRUCTION_NODE,
                                                Node.CDATA_SECTION_NODE):
            self._place(node, 0, node, len(node.nodeValue or ""))
        else:
            self._place(node, 0, node, len(getattr(node, "_children", ()) or ()))

    def _text_rects(self):
        start, end = self._node("start"), self._node("end")
        if start is None or end is None:
            return ()
        if getattr(start, "nodeType", None) not in (Node.TEXT_NODE, Node.CDATA_SECTION_NODE,
                                                     Node.COMMENT_NODE) and \
                getattr(end, "nodeType", None) not in (Node.TEXT_NODE, Node.CDATA_SECTION_NODE,
                                                       Node.COMMENT_NODE):
            return ()
        from .text_boxes import text_range_rects
        return text_range_rects(start, self._offset("start"), end, self._offset("end"))

    def fn_getClientRects(self, *_extra):
        text_rects = self._text_rects()
        if text_rects:
            return DOMRectList(values=tuple(DOMRect(*rect) for rect in text_rects))
        rects = []
        for node in self._selected_children():
            if not is_element(node):
                continue
            rects.extend(node.fn_getClientRects()._items())
        return DOMRectList(values=tuple(rects))

    def fn_getBoundingClientRect(self, *_extra):
        rects = self.fn_getClientRects()._items()
        if not rects:
            return DOMRect(0, 0, 0, 0)
        left = min(rect.get_left() for rect in rects)
        top = min(rect.get_top() for rect in rects)
        right = max(rect.get_right() for rect in rects)
        bottom = max(rect.get_bottom() for rect in rects)
        return DOMRect(left, top, right - left, bottom - top)

    def get_commonAncestorContainer(self):
        start = self._node("start")
        end = self._node("end")
        if start is None or end is None:
            return pyv8.Null
        if start is end:
            return start
        seen = set()
        node = end
        while node is not None:
            seen.add(id(node))
            node = getattr(node, "parentNode", None)
        node = start
        while node is not None:
            if id(node) in seen:
                return node
            node = getattr(node, "parentNode", None)
        return pyv8.Null
