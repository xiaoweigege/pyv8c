"""``queryCommandState`` and ``execCommand`` for editable selections."""

from pyv8c import pyv8

from .nodes import Node

_CHARACTER_NODE_TYPES = (Node.TEXT_NODE, Node.COMMENT_NODE,
                         Node.PROCESSING_INSTRUCTION_NODE, Node.CDATA_SECTION_NODE)


def is_editable(node):
    """Whether *node* sits inside editable content (``contenteditable`` or design mode)."""
    document = getattr(node, 'ownerDocument', None)
    if getattr(document, 'design_mode', 'off') == 'on':
        return True
    current = node if getattr(node, 'nodeType', None) == Node.ELEMENT_NODE else getattr(node, 'parentElement', None)
    while current is not None and getattr(current, 'nodeType', None) == Node.ELEMENT_NODE:
        attributes = getattr(current, 'attributes', {})
        if 'contenteditable' in attributes:
            return str(attributes.get('contenteditable', '')).strip().lower() in ('', 'true', 'plaintext-only')
        if getattr(current, 'localName', '') in ('textarea', 'input'):
            return True
        current = getattr(current, 'parentElement', None)
    return False


def _style_of(element):
    from ..css.cascade import _document_style
    document = getattr(element, 'ownerDocument', None)
    if document is None:
        return {}
    return _document_style(element, document)


def _weight_is_bold(weight):
    text = str(weight).strip().lower()
    if text in ('bold', 'bolder'):
        return True
    try:
        return float(text) >= 600
    except ValueError:
        return False


def _start_element(document):
    selection = document.fn_getSelection()
    if selection.get_rangeCount() == 0:
        return None, False
    start = selection.fn_getRangeAt(0).get_startContainer()
    if start is None:
        return None, False
    element = start if getattr(start, 'nodeType', None) == Node.ELEMENT_NODE else getattr(start, 'parentElement', None)
    return element, not selection.get_isCollapsed()


def query_command_state(document, command):
    command = str(command).strip().lower()
    from .layout import document_has_layout
    if not document_has_layout(document):
        return False
    element, _has_selection = _start_element(document)
    if element is None:
        return False
    style = _style_of(element)
    tag = str(getattr(element, 'localName', '')).lower()
    if command == 'bold':
        return tag in ('b', 'strong') or _weight_is_bold(style.get('font-weight', '400'))
    if command == 'italic':
        return tag in ('i', 'em') or str(style.get('font-style', 'normal')).lower() in ('italic', 'oblique')
    decoration = str(style.get('text-decoration-line', style.get('text-decoration', 'none'))).lower()
    if command == 'underline':
        return tag in ('u', 'ins') or 'underline' in decoration
    if command == 'strikethrough':
        return tag in ('s', 'strike', 'del') or 'line-through' in decoration
    return False


def _selection_bounds(document):
    selection = document.fn_getSelection()
    if selection.get_rangeCount() == 0:
        return None
    rng = selection.fn_getRangeAt(0)
    return (rng.get_startContainer(), rng.get_startOffset(),
            rng.get_endContainer(), rng.get_endOffset(), selection)


def delete_selection(document):
    """Delete the selected content and collapse the selection at the deletion point."""
    bounds = _selection_bounds(document)
    if bounds is None:
        return False
    start_node, start_offset, end_node, end_offset, selection = bounds
    if start_node is end_node and getattr(start_node, 'nodeType', None) in _CHARACTER_NODE_TYPES:
        if end_offset > start_offset:
            start_node.fn_deleteData(start_offset, end_offset - start_offset)
        selection._collapse_to(start_node, start_offset)
        return True
    if not is_editable(start_node):
        return False
    from .text_boxes import text_nodes_in_range
    slices = text_nodes_in_range(start_node, start_offset, end_node, end_offset)
    if not slices:
        return False
    first_node, first_low = slices[0][0], slices[0][1]
    for node, low, high in reversed(slices):
        if high > low:
            node.fn_deleteData(low, high - low)
    selection._collapse_to(first_node, first_low)
    return True


def exec_command(document, command, show_ui=False, value=""):
    name = str(command).strip().lower()
    from .layout import document_has_layout
    if not document_has_layout(document):
        return name == 'selectall'
    selection = document.fn_getSelection()
    if name in ('delete', 'forwarddelete'):
        if selection.get_rangeCount() == 0 or selection.get_isCollapsed():
            return True
        start = selection.fn_getRangeAt(0).get_startContainer()
        if start is None or not is_editable(start):
            return False
        return delete_selection(document)
    if name == 'inserttext':
        bounds = _selection_bounds(document)
        if bounds is None:
            return False
        start_node, start_offset, end_node, end_offset, selection = bounds
        if not is_editable(start_node):
            return False
        text = str(value)
        if start_node is end_node and getattr(start_node, 'nodeType', None) in _CHARACTER_NODE_TYPES:
            start_node.fn_replaceData(start_offset, end_offset - start_offset, text)
            selection._collapse_to(start_node, start_offset + len(text))
            return True
        if not selection.get_isCollapsed():
            delete_selection(document)
        bounds = _selection_bounds(document)
        node, offset, _en, _eo, selection = bounds
        if getattr(node, 'nodeType', None) in _CHARACTER_NODE_TYPES:
            node.fn_insertData(offset, text)
            selection._collapse_to(node, offset + len(text))
            return True
        return False
    if name == 'selectall':
        body = document.get_body()
        if body is pyv8.Null:
            return False
        selection.fn_selectAllChildren(body)
        return True
    return False
