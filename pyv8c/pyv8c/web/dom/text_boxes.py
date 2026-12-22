"""Text line boxes and caret offsets, measured from the parent element's layout box.

The native flow lays out block boxes; line boxes are reconstructed here from the
shaped run of a text node and its computed font.  Good enough for single-line
text, which is what caret and range geometry read on fixed-size content.
"""
from .nodes import Node

_CHARACTER_NODE_TYPES = (Node.TEXT_NODE, Node.COMMENT_NODE,
                         Node.PROCESSING_INSTRUCTION_NODE, Node.CDATA_SECTION_NODE)


def _element_box(element):
    from .layout import document_has_layout, layout_snapshot
    document = getattr(element, 'ownerDocument', None)
    if document is None or not document_has_layout(document):
        return None, None
    boxes, styles = layout_snapshot(document)
    return boxes.get(element), styles.get(element)


def _text_style(element):
    from ..css.cascade import _document_style
    document = element.ownerDocument
    _box, style = _element_box(element)
    if style is not None:
        return style
    return _document_style(element, document) if document is not None else {}


def shaped_text(element, text):
    """``(run, metrics, style, size, environment)`` for *text* in *element*'s font."""
    from .font_measurement import _environment_for, _font_metrics, _font_size, _shaped
    style = _text_style(element)
    environment = _environment_for(element)
    run, _record = _shaped(text, style, environment)
    metrics = _font_metrics(style, environment)
    return run, metrics, style, _font_size(style), environment


def _line_height(style, metrics, size):
    value = str(style.get('line-height', 'normal')).strip().lower()
    if value.endswith('px'):
        try:
            return float(value[:-2])
        except ValueError:
            pass
    if metrics is not None and metrics.height:
        return metrics.height
    return size * 1.2


def _prefixes(run, text, style, size):
    """The x offset of every character boundary in *text*, in pixels."""
    from .font_measurement import _spacing
    positions = [0.0] * (len(text) + 1)
    for index in range(len(text) + 1):
        advance = run.advance_between(0, index) if run is not None else 0.0
        positions[index] = advance + _spacing(text[:index], style, size)
    return positions


def text_node_rect(text_node, start=None, end=None):
    """The line box a text node's ``[start, end)`` occupies, or ``None`` unrendered."""
    data = getattr(text_node, 'nodeValue', '') or ''
    start = 0 if start is None else max(0, min(int(start), len(data)))
    end = len(data) if end is None else max(start, min(int(end), len(data)))
    element = getattr(text_node, 'parentElement', None)
    if element is None:
        return None
    box, _style = _element_box(element)
    if box is None:
        return None
    run, metrics, style, size, _environment = shaped_text(element, data)
    height = metrics.height if metrics is not None and metrics.height else size
    line_height = _line_height(style, metrics, size)
    left = float(box.left) + float(box.border.get('left', 0.0)) + float(box.padding.get('left', 0.0))
    top = float(box.top) + float(box.border.get('top', 0.0)) + float(box.padding.get('top', 0.0))
    if run is not None and run.width:
        width = run.advance_between(start, end)
    else:
        from .font_measurement import _spacing
        width = 0.0
        if data:
            width = size * 0.6 * (end - start)
        width += _spacing(data[start:end], style, size)
    if run is not None:
        from .font_measurement import _spacing
        width += _spacing(data[start:end], style, size)
    line_top = top + (line_height - height) / 2.0
    return left, line_top, width, height


def _boundary_offsets(text_node):
    data = getattr(text_node, 'nodeValue', '') or ''
    element = getattr(text_node, 'parentElement', None)
    if element is None:
        return None, data
    run, _metrics, style, size, _environment = shaped_text(element, data)
    return _prefixes(run, data, style, size), data


def caret_offset_for_point(text_node, x, y):
    """Chrome's caret offset for a point inside a single-line text node."""
    rect = text_node_rect(text_node)
    if rect is None:
        return None
    left, top, width, height = rect
    data = getattr(text_node, 'nodeValue', '') or ''
    if not data:
        return 0
    if y < top:
        return 0
    if y > top + height:
        return len(data)
    positions, data = _boundary_offsets(text_node)
    if positions is None:
        return 0
    if x <= left:
        return 0
    if x >= left + positions[-1]:
        return len(data)
    target = x - left
    best, best_distance = 0, abs(positions[0] - target)
    for index, position in enumerate(positions[1:], 1):
        distance = abs(position - target)
        if distance < best_distance:
            best, best_distance = index, distance
    return best


def _descendant_text_nodes(element):
    stack = list(reversed(getattr(element, '_children', ()) or ()))
    while stack:
        node = stack.pop()
        if getattr(node, 'nodeType', None) in _CHARACTER_NODE_TYPES:
            if getattr(node, 'nodeValue', ''):
                yield node
            continue
        stack.extend(reversed(getattr(node, '_children', ()) or ()))


def caret_from_point(document, x, y):
    """``(text_node, offset)`` for a viewport point, or ``None`` when unrendered."""
    from .hit_testing import element_from_point
    element = element_from_point(document, x, y)
    if element is None:
        return None
    if getattr(element, 'nodeType', None) in _CHARACTER_NODE_TYPES:
        candidates = [element]
    else:
        candidates = list(_descendant_text_nodes(element))
    fallback = None
    for node in candidates:
        rect = text_node_rect(node)
        if rect is None:
            continue
        left, top, width, height = rect
        if top <= y <= top + height:
            return node, caret_offset_for_point(node, x, y)
        if fallback is None:
            fallback = node
    if fallback is not None:
        return fallback, caret_offset_for_point(fallback, x, y)
    return None


def text_nodes_in_range(start_node, start_offset, end_node, end_offset):
    """Text nodes intersecting a range, with their selected ``(lo, hi)`` slices."""
    from .range import _point_order
    if start_node is None or end_node is None:
        return ()
    root = start_node.root_node()
    stack = [root]
    nodes = []
    while stack:
        node = stack.pop()
        if getattr(node, 'nodeType', None) in _CHARACTER_NODE_TYPES:
            if getattr(node, 'nodeValue', ''):
                nodes.append(node)
            continue
        stack.extend(reversed(getattr(node, '_children', ()) or ()))
    selected = []
    for node in nodes:
        length = len(node.nodeValue or '')
        if node is not start_node:
            order = _point_order(node, 0, start_node, start_offset)
            if order is None or order < 0:
                continue
        if node is not end_node:
            order = _point_order(node, length, end_node, end_offset)
            if order is None or order > 0:
                continue
        low = start_offset if node is start_node else 0
        high = end_offset if node is end_node else length
        low, high = max(0, min(low, length)), max(0, min(high, length))
        if low <= high:
            selected.append((node, low, high))
    return tuple(selected)


def text_range_rects(start_node, start_offset, end_node, end_offset):
    """DOMRect argument tuples for the text a range selects."""
    rects = []
    for node, low, high in text_nodes_in_range(start_node, start_offset, end_node, end_offset):
        if node is start_node and node is end_node and low == high:
            continue
        rect = text_node_rect(node, low, high)
        if rect is not None:
            rects.append(rect)
    return rects
