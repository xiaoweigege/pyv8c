"""The document selection: an anchor/focus pair plus the range pages read back.

A selection holds one range view.  Anchor and focus may appear in either order;
``direction`` records whether the selection was created forward, backward, or by
``addRange`` (``none``).  Moving and extending follow Chrome's caret boundaries
for characters, words, lines, sentences, paragraphs and documents.
"""
from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import MISSING, integer, interface_value, missing_error
from ..page_errors import InvalidStateError, PageTypeError, dom_exception
from .nodes import Node

_CHARACTER_NODE_TYPES = (Node.TEXT_NODE, Node.COMMENT_NODE,
                         Node.PROCESSING_INSTRUCTION_NODE, Node.CDATA_SECTION_NODE)


def _node_length(node):
    if getattr(node, 'nodeType', None) in _CHARACTER_NODE_TYPES:
        return len(getattr(node, 'nodeValue', '') or '')
    return len(getattr(node, '_children', ()) or ())


def _selection_point(node, offset, method, position):
    if not isinstance(node, Node):
        raise PageTypeError(
            f"Failed to execute '{method}' on 'Selection': parameter {position} is not of type 'Node'.")
    offset = integer(offset)
    length = _node_length(node)
    if offset < 0 or offset > length:
        raise dom_exception(
            'IndexSizeError',
            f"Failed to execute '{method}' on 'Selection': The offset {offset} is larger than "
            f"the node's length ({length}).")
    return node, offset


def _is_word(character):
    return character.isalnum() or character == '_'


def _word_forward(data, position):
    index, length = position, len(data)
    if index < length and not _is_word(data[index]):
        while index < length and not _is_word(data[index]):
            index += 1
    while index < length and _is_word(data[index]):
        index += 1
    return index


def _word_backward(data, position):
    index = position
    if index > 0 and not _is_word(data[index - 1]):
        while index > 0 and not _is_word(data[index - 1]):
            index -= 1
    while index > 0 and _is_word(data[index - 1]):
        index -= 1
    return index


def _line_start(data, position):
    return data.rfind('\n', 0, position) + 1


def _line_end(data, position):
    found = data.find('\n', position)
    return len(data) if found == -1 else found


def _sentence_forward(data, position):
    for index in range(position, len(data)):
        if data[index] in '.!?' and (index + 1 == len(data) or data[index + 1].isspace()):
            index += 1
            while index < len(data) and data[index] == ' ':
                index += 1
            return index
    return len(data)


def _sentence_backward(data, position):
    index = position - 1
    while index >= 0:
        if data[index] in '.!?' and (index + 1 == len(data) or data[index + 1].isspace()):
            return index + 1
        index -= 1
    return 0


def _paragraph_forward(data, position):
    found = data.find('\n\n', position)
    return len(data) if found == -1 else found + 2


def _paragraph_backward(data, position):
    found = data.rfind('\n\n', 0, position)
    return 0 if found == -1 else found + 2


def _step(data, position, granularity, sign):
    """The position ``sign`` steps (1 forward, -1 backward) from ``position``."""
    forward = sign > 0
    if granularity in ('character', 'letter'):
        return max(0, min(len(data), position + sign))
    if granularity in ('word', 'wordboundary'):
        return _word_forward(data, position) if forward else _word_backward(data, position)
    if granularity in ('lineboundary', 'line'):
        return _line_end(data, position) if forward else _line_start(data, position)
    if granularity == 'sentence':
        return _sentence_forward(data, position) if forward else _sentence_backward(data, position)
    if granularity == 'paragraph':
        return _paragraph_forward(data, position) if forward else _paragraph_backward(data, position)
    if granularity == 'documentboundary':
        return len(data) if forward else 0
    return position


@interface("Selection", None)
class Selection:
    """A live selection owned by one document or shadow root."""

    def __init__(self, document=None, **_):
        self._document = document
        self._anchor_node = None
        self._anchor_offset = 0
        self._focus_node = None
        self._focus_offset = 0
        self._direction = 'none'
        self._range = None
        self._owned_range = False

    def _has_range(self):
        return self._anchor_node is not None and self._focus_node is not None

    def _order(self):
        from .range import _point_order
        order = _point_order(self._anchor_node, self._anchor_offset,
                             self._focus_node, self._focus_offset)
        return -1 if order is None else order

    def _bounds(self):
        order = self._order()
        if order > 0:
            return (self._focus_node, self._focus_offset,
                    self._anchor_node, self._anchor_offset)
        return (self._anchor_node, self._anchor_offset,
                self._focus_node, self._focus_offset)

    def _sync_range(self):
        if not self._has_range():
            self._range = None
            return
        from .range import Range
        if self._range is None or not self._owned_range:
            self._range = Range(document=self._document)
            self._owned_range = True
        start_node, start_offset, end_node, end_offset = self._bounds()
        self._range._place(start_node, start_offset, end_node, end_offset)

    def _set(self, anchor_node, anchor_offset, focus_node, focus_offset, direction):
        self._anchor_node, self._anchor_offset = anchor_node, anchor_offset
        self._focus_node, self._focus_offset = focus_node, focus_offset
        self._direction = direction
        self._sync_range()

    def _collapse_to(self, node, offset):
        self._set(node, offset, node, offset, 'none')

    def get_anchorNode(self):
        return self._anchor_node if self._anchor_node is not None else pyv8.Null

    def get_anchorOffset(self):
        return self._anchor_offset if self._has_range() else 0

    def get_focusNode(self):
        return self._focus_node if self._focus_node is not None else pyv8.Null

    def get_focusOffset(self):
        return self._focus_offset if self._has_range() else 0

    def get_isCollapsed(self):
        return not self._has_range() or (
            self._anchor_node is self._focus_node and self._anchor_offset == self._focus_offset)

    def get_rangeCount(self):
        return 1 if self._has_range() else 0

    def get_type(self):
        if not self._has_range():
            return 'None'
        if self.get_isCollapsed():
            return 'Caret'
        return 'Range'

    def get_direction(self):
        return self._direction if self._has_range() else 'none'

    def get_baseNode(self):
        return self.get_anchorNode()

    def get_baseOffset(self):
        return self.get_anchorOffset()

    def get_extentNode(self):
        return self.get_focusNode()

    def get_extentOffset(self):
        return self.get_focusOffset()

    def fn_getRangeAt(self, index=MISSING, *_extra):
        if index is MISSING:
            raise missing_error("Selection", "getRangeAt", 1, 0, constructor=False)
        index = integer(index)
        if index != 0 or not self._has_range():
            raise dom_exception(
                "IndexSizeError",
                f"Failed to execute 'getRangeAt' on 'Selection': {index} is not a valid index.")
        self._sync_range()
        return self._range

    def fn_addRange(self, range=MISSING, *_extra):
        if range is MISSING:
            raise missing_error("Selection", "addRange", 1, 0, constructor=False)
        range = interface_value(range, "Range", "Selection", "addRange", 1, nullable=False)
        if self._has_range():
            return
        start_node = range.get_startContainer()
        end_node = range.get_endContainer()
        if start_node is pyv8.Null or end_node is pyv8.Null:
            return
        self._anchor_node, self._anchor_offset = start_node, range.get_startOffset()
        self._focus_node, self._focus_offset = end_node, range.get_endOffset()
        self._direction = 'none'
        self._range = range
        self._owned_range = False

    def fn_removeRange(self, range=MISSING, *_extra):
        if range is MISSING:
            raise missing_error("Selection", "removeRange", 1, 0, constructor=False)
        if not self._has_range():
            raise dom_exception(
                "NotFoundError",
                "Failed to execute 'removeRange' on 'Selection': The given range isn't in document.")
        if self._range is range or self._range is None:
            self.fn_removeAllRanges()

    def _clear(self):
        self._anchor_node = self._focus_node = None
        self._anchor_offset = self._focus_offset = 0
        self._direction = 'none'
        self._range = None
        self._owned_range = False

    def fn_removeAllRanges(self, *_extra):
        self._clear()

    def fn_empty(self, *_extra):
        self._clear()

    def _require_range(self, method):
        if not self._has_range():
            raise InvalidStateError(
                f"Failed to execute '{method}' on 'Selection': there is no selection.")

    def fn_collapse(self, node=MISSING, offset=0, *_extra):
        if node is MISSING:
            raise missing_error("Selection", "collapse", 1, 0, constructor=False)
        node, offset = _selection_point(node, offset, 'collapse', 1)
        self._collapse_to(node, offset)

    def fn_setPosition(self, node=MISSING, offset=0, *_extra):
        if node is MISSING:
            raise missing_error("Selection", "setPosition", 1, 0, constructor=False)
        node, offset = _selection_point(node, offset, 'setPosition', 1)
        if not self._has_range() or self.get_isCollapsed():
            self._collapse_to(node, offset)
            return
        self._focus_node, self._focus_offset = node, offset
        self._sync_range()

    def fn_extend(self, node=MISSING, offset=0, *_extra):
        if node is MISSING:
            raise missing_error("Selection", "extend", 1, 0, constructor=False)
        node, offset = _selection_point(node, offset, 'extend', 1)
        if not self._has_range():
            self._collapse_to(node, offset)
            return
        from .range import _point_order
        order = _point_order(self._anchor_node, self._anchor_offset, node, offset)
        self._focus_node, self._focus_offset = node, offset
        self._direction = ('forward' if order is not None and order <= 0
                           else 'backward' if order is not None else 'none')
        self._sync_range()

    def fn_setBaseAndExtent(self, anchorNode=MISSING, anchorOffset=MISSING,
                            focusNode=MISSING, focusOffset=MISSING, *_extra):
        if anchorNode is MISSING:
            raise missing_error("Selection", "setBaseAndExtent", 4, 0, constructor=False)
        if anchorOffset is MISSING:
            raise missing_error("Selection", "setBaseAndExtent", 4, 1, constructor=False)
        if focusNode is MISSING:
            raise missing_error("Selection", "setBaseAndExtent", 4, 2, constructor=False)
        if focusOffset is MISSING:
            raise missing_error("Selection", "setBaseAndExtent", 4, 3, constructor=False)
        anchor_node, anchor_offset = _selection_point(
            anchorNode, anchorOffset, 'setBaseAndExtent', 1)
        focus_node, focus_offset = _selection_point(
            focusNode, focusOffset, 'setBaseAndExtent', 3)
        from .range import _point_order
        order = _point_order(anchor_node, anchor_offset, focus_node, focus_offset)
        direction = ('none' if order == 0 else 'forward' if order is not None and order < 0
                     else 'backward' if order is not None else 'none')
        self._set(anchor_node, anchor_offset, focus_node, focus_offset, direction)

    def fn_selectAllChildren(self, node=MISSING, *_extra):
        if node is MISSING:
            raise missing_error("Selection", "selectAllChildren", 1, 0, constructor=False)
        if not isinstance(node, Node):
            raise PageTypeError(
                "Failed to execute 'selectAllChildren' on 'Selection': parameter 1 is not of type 'Node'.")
        self._set(node, 0, node, _node_length(node), 'forward')

    def fn_collapseToStart(self, *_extra):
        self._require_range('collapseToStart')
        start_node, start_offset, _end_node, _end_offset = self._bounds()
        self._collapse_to(start_node, start_offset)

    def fn_collapseToEnd(self, *_extra):
        self._require_range('collapseToEnd')
        _start_node, _start_offset, end_node, end_offset = self._bounds()
        self._collapse_to(end_node, end_offset)

    def fn_containsNode(self, node=MISSING, allow_partial=False, *_extra):
        if node is MISSING:
            raise missing_error("Selection", "containsNode", 1, 0, constructor=False)
        interface_value(node, "Node", "Selection", "containsNode", 1, nullable=False)
        if not self._has_range():
            return False
        from .range import _point_order
        start_node, start_offset, end_node, end_offset = self._bounds()
        if node.root_node() is not start_node.root_node():
            return False
        ancestors = list(node._ancestors())
        inside_start = (node is start_node or start_node in ancestors)
        inside_end = (node is end_node or end_node in ancestors)
        if inside_start or inside_end or len(ancestors) > 2:
            return True
        order_start = _point_order(node, 0, start_node, start_offset)
        order_end = _point_order(node, _node_length(node), end_node, end_offset)
        if order_start is None or order_end is None:
            return False
        if not allow_partial:
            return order_start <= 0 and order_end >= 0
        return order_start < 0 and order_end > 0

    def fn_deleteFromDocument(self, *_extra):
        from .editing import delete_selection
        if self._has_range() and not self.get_isCollapsed():
            delete_selection(self._document)
        else:
            self._clear()

    def fn_modify(self, alter=MISSING, direction=MISSING, granularity=MISSING, *_extra):
        if alter is MISSING:
            raise missing_error("Selection", "modify", 3, 0, constructor=False)
        if direction is MISSING:
            raise missing_error("Selection", "modify", 3, 1, constructor=False)
        if granularity is MISSING:
            raise missing_error("Selection", "modify", 3, 2, constructor=False)
        alter = str(alter).lower()
        direction = str(direction).lower()
        granularity = str(granularity).lower()
        from .layout import document_has_layout
        if not document_has_layout(self._document):
            return
        forward = direction in ('forward', 'right')
        sign = 1 if forward else -1
        if alter == 'move':
            node, offset = self._focus_node, self._focus_offset
            if node is None or getattr(node, 'nodeType', None) not in _CHARACTER_NODE_TYPES:
                return
            data = getattr(node, 'nodeValue', '') or ''
            self._collapse_to(node, _step(data, offset, granularity, sign))
            return
        if alter != 'extend' or not self._has_range():
            return
        from .range import _point_order
        collapsed = self.get_isCollapsed()
        move_anchor = (self._direction == 'forward' or
                       (self._direction == 'none' and not collapsed)) and not forward
        move_anchor = move_anchor or (self._direction == 'backward' and forward)
        if collapsed:
            node, offset = self._focus_node, self._focus_offset
            if node is None or getattr(node, 'nodeType', None) not in _CHARACTER_NODE_TYPES:
                return
            data = getattr(node, 'nodeValue', '') or ''
            target = _step(data, offset, granularity, sign)
            self._set(node, offset, node, target,
                      'forward' if forward else 'backward')
            return
        if move_anchor:
            node, offset = self._anchor_node, self._anchor_offset
        else:
            node, offset = self._focus_node, self._focus_offset
        if node is None or getattr(node, 'nodeType', None) not in _CHARACTER_NODE_TYPES:
            return
        data = getattr(node, 'nodeValue', '') or ''
        target = _step(data, offset, granularity, sign)
        if move_anchor:
            anchor_node, anchor_offset = node, target
            focus_node, focus_offset = self._focus_node, self._focus_offset
        else:
            anchor_node, anchor_offset = self._anchor_node, self._anchor_offset
            focus_node, focus_offset = node, target
        order = _point_order(anchor_node, anchor_offset, focus_node, focus_offset)
        self._set(anchor_node, anchor_offset, focus_node, focus_offset,
                  'forward' if order is not None and order <= 0 else 'backward')

    def fn_toString(self, *_extra):
        if not self._has_range():
            return ''
        self._sync_range()
        return self._range.fn_toString()
