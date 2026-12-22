"""Scrollbar thickness reserved by scroll containers, as Chrome on macOS lays them out.

Classic scrollbars take 15px and the ``thin`` style 11px; ``none`` takes none.  A
reserved scrollbar shrinks the box's client area and the used CSS size along the
other axis.
"""

#: Scrollbar thickness by ``scrollbar-width`` keyword, in CSS pixels.
THICKNESS = {'auto': 15.0, 'thin': 11.0}


def _thickness(computed):
    style = str(computed.get('scrollbar-width', 'auto')).strip().lower()
    return THICKNESS.get(style, 0.0)


def _scrolls(values, axis, box):
    value = str(values.get(f'overflow-{axis}', 'visible')).strip().lower()
    if value == 'scroll':
        return True
    if value != 'auto' or box is None:
        return False
    extent = getattr(box, 'overflow_bottom' if axis == 'y' else 'overflow_right', None)
    if extent is None:
        return False
    return extent > (box.height if axis == 'y' else box.width)


def vertical_scrollbar(computed, box=None):
    """Width the vertical scrollbar takes from the padding box, in pixels."""
    return _thickness(computed) if _scrolls(computed, 'y', box) else 0.0


def horizontal_scrollbar(computed, box=None):
    """Height the horizontal scrollbar takes from the padding box, in pixels."""
    return _thickness(computed) if _scrolls(computed, 'x', box) else 0.0
