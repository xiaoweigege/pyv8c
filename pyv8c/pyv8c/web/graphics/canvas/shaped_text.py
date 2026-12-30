"""``ShapedText`` and ``GlyphRun``: the Canvas extended text metrics surface."""

import math

from ....idl import interface
from ....foundation.arguments import (MISSING, IdlArgumentError, integer,
                                      missing_error, number)
from ...page_errors import IndexSizeError, PageTypeError
from ...dom.rect import DOMRectReadOnly
from .text import TextMetrics
from .text_cluster import TextCluster
from .text_layout import f32

__all__ = ["GlyphRun", "ShapedText", "actual_bounding_box", "check_range",
           "enforce_unsigned_long", "index_error_message", "selection_rects",
           "strict_double", "text_clusters", "utf16_length"]


def utf16_length(layout):
    if layout is None:
        return 0
    return len(layout.text.encode("utf-16-le", "surrogatepass")) // 2


def enforce_unsigned_long(value, interface, member):
    try:
        return integer(value, bits=32, signed=False, enforce_range=True)
    except IdlArgumentError as exc:
        raise PageTypeError(
            f"Failed to execute '{member}' on '{interface}': {exc}") from exc


def strict_double(value, interface, member):
    try:
        converted = float(number(value))
    except (TypeError, ValueError) as exc:
        raise PageTypeError(
            f"Failed to execute '{member}' on '{interface}':"
            " The provided value is not a finite number.") from exc
    if not math.isfinite(converted):
        raise PageTypeError(
            f"Failed to execute '{member}' on '{interface}':"
            " The provided double value is non-finite.")
    return converted


def index_error_message(member, interface, name, given, bound):
    equal = "or equal to " if given == bound else ""
    return (f"Failed to execute '{member}' on '{interface}': The {name} provided "
            f"({given}) is greater than {equal}the maximum bound ({bound}).")


def _raise_index_error(member, interface, name, given, bound):
    raise IndexSizeError(index_error_message(member, interface, name, given, bound))


def check_range(total, start, end, interface, member):
    """Blink's strict ``CheckRange``: ``start < len`` and ``end <= len``."""
    if start < total and end <= total:
        return
    is_start = start >= total
    given = start if is_start else end
    name = "start" if is_start else "end"
    _raise_index_error(member, interface, name, given, total)


def selection_rects(layout, total, start, end, interface, member):
    if start > total or end > total:
        is_start = start > total
        given = start if is_start else end
        name = "start" if is_start else "end"
        _raise_index_error(member, interface, name, given, total)
    if layout is None:
        return []
    metrics = layout.glyph_metrics()
    font_ascent = metrics["font_ascent"]
    font_descent = metrics["font_descent"]
    height = font_ascent + font_descent
    y = -font_ascent
    rects = []
    directions = []
    align_dx = layout.text_align_dx
    for run in layout.runs:
        run_start = run.start
        run_end = run.end
        if start >= end:
            if run_start <= end <= run_end:
                local = end - run_start
                from_x = f32(run.caret_position(local, False) + run.x)
                to_x = f32(run.caret_position(local, True) + run.x)
                if from_x < to_x:
                    rects.append((f32(from_x - align_dx), y,
                                  f32(to_x - from_x), height))
                else:
                    rects.append((f32(to_x - align_dx), y,
                                  f32(from_x - to_x), height))
                directions.append(run.direction)
            continue
        if run_end <= start or run_start >= end:
            continue
        starting = start - run_start if start > run_start else 0
        ending = min(end - run_start, run_end - run_start)
        from_x = f32(run.caret_position(starting, False) + run.x)
        to_x = f32(run.caret_position(ending, True) + run.x)
        if from_x < to_x:
            rects.append((f32(from_x - align_dx), y,
                          f32(to_x - from_x), height))
        else:
            rects.append((f32(to_x - align_dx), y,
                          f32(from_x - to_x), height))
        directions.append(run.direction)

    if len(rects) >= 2:
        index = len(rects) - 1
        while index > 0:
            if directions[index] == directions[index - 1]:
                lhs = rects[index - 1]
                rhs = rects[index]
                lhs_right = lhs[0] + lhs[2]
                rhs_right = rhs[0] + rhs[2]
                if abs(rhs_right - lhs[0]) <= 0.1:
                    rects[index - 1] = (rhs[0], rhs[1],
                                        lhs_right - rhs[0], rhs[3])
                    del rects[index]
                    del directions[index]
                elif abs(rhs[0] - lhs_right) <= 0.1:
                    rects[index - 1] = (lhs[0], lhs[1],
                                        rhs_right - lhs[0], lhs[3])
                    del rects[index]
                    del directions[index]
            index -= 1
    return [DOMRectReadOnly(float(x), float(y), float(width), float(height))
            for x, y, width, height in rects]


def actual_bounding_box(layout, total, start, end, interface, member):
    check_range(total, start, end, interface, member)
    if layout is None:
        return DOMRectReadOnly(0.0, 0.0, 0.0, 0.0)
    x, y, width, height = layout.range_bounds(start, end)
    return DOMRectReadOnly(
        f32(x - layout.text_align_dx), f32(y + layout.baseline_y),
        width, height)


def _align_delta(width, align, direction):
    if align == "right":
        return width
    if align == "center":
        return f32(width / 2.0)
    if align == "left":
        return 0.0
    if align == "start":
        return 0.0 if direction != "rtl" else width
    if align == "end":
        return width if direction != "rtl" else 0.0
    return 0.0


def text_clusters(shaped_text, layout, total, start, end, options,
                  interface, member, *, validate):
    if validate:
        check_range(total, start, end, interface, member)
    if layout is None:
        return []
    clusters = layout.clusters_in_range(start, end)
    if not clusters:
        return []
    align = options.get("align", layout.context_align)
    baseline = options.get("baseline", layout.baseline)
    align_dx = layout.text_align_dx
    baseline_y = f32(layout.baseline_y - layout.baseline_offset(baseline))
    result = []
    for run, cluster in clusters:
        x = cluster.x + _align_delta(cluster.width, align, layout.base_direction)
        x -= align_dx
        result.append(TextCluster(shaped_text, x, baseline_y,
                                  cluster.start, cluster.end, align, baseline))
    return result


@interface("GlyphRun", None)
class GlyphRun:
    """A range of a ShapedText: a font/direction run or a minimal cluster."""

    def __init__(self, start=0, end=0, x=0.0, y=0.0, width=0.0,
                 shaped_text=None, face=None, **_):
        self._start = int(start)
        self._end = int(end)
        self._x = float(x)
        self._y = float(y)
        self._width = float(width)
        self._shaped_text = shaped_text
        self._face = face
        self._text_metrics = None

    def get_start(self): return self._start
    def get_end(self): return self._end
    def get_x(self): return self._x
    def get_y(self): return self._y
    def get_width(self): return self._width

    def fn_textMetrics(self, *_extra):
        if self._text_metrics is None:
            layout = self._shaped_text._layout
            values = layout.range_metrics(self._start, self._end, self._x,
                                          self._width, self._face)
            self._text_metrics = TextMetrics(
                **values, shaped_text=self._shaped_text, baseline_y=layout.baseline_y)
        return self._text_metrics


@interface("ShapedText", None)
class ShapedText:
    """The shaped form of one canvas text string under a captured style."""

    def __init__(self, layout=None, **_):
        self._layout = layout

    def get_width(self):
        return 0.0 if self._layout is None else self._layout.width

    def _text_length(self):
        return utf16_length(self._layout)

    def _require_args(self, member, start, end):
        if start is MISSING:
            raise missing_error("ShapedText", member, 2, 0, constructor=False)
        if end is MISSING:
            raise missing_error("ShapedText", member, 2, 1, constructor=False)

    def fn_glyphRuns(self, *_extra):
        layout = self._layout
        if layout is None:
            return []
        return [GlyphRun(start, end, x, 0.0, width, self, face)
                for start, end, x, width, _direction, face in layout.glyph_runs()]

    def _glyph_clusters_for(self, start, end):
        layout = self._layout
        result = []
        if layout is None:
            return result
        for _run, cluster in layout.clusters_in_range(start, end):
            result.append(GlyphRun(
                cluster.start, cluster.end,
                f32(cluster.x - layout.text_align_dx), 0.0, cluster.width,
                self, cluster.face))
        return result

    def fn_glyphClusters(self, start=MISSING, end=MISSING, *_extra):
        total = self._text_length()
        if start is MISSING and end is MISSING:
            if total == 0 or self._layout is None:
                return []
            return self._glyph_clusters_for(0, total)
        self._require_args("glyphClusters", start, end)
        start_value = enforce_unsigned_long(start, "ShapedText", "glyphClusters")
        end_value = enforce_unsigned_long(end, "ShapedText", "glyphClusters")
        check_range(total, start_value, end_value, "ShapedText", "glyphClusters")
        return self._glyph_clusters_for(start_value, end_value)

    def fn_selectionRects(self, start=MISSING, end=MISSING, *_extra):
        self._require_args("selectionRects", start, end)
        start_value = enforce_unsigned_long(start, "ShapedText", "selectionRects")
        end_value = enforce_unsigned_long(end, "ShapedText", "selectionRects")
        return selection_rects(self._layout, self._text_length(),
                               start_value, end_value, "ShapedText",
                               "selectionRects")

    def fn_actualBoundingBox(self, start=MISSING, end=MISSING, *_extra):
        self._require_args("actualBoundingBox", start, end)
        start_value = enforce_unsigned_long(start, "ShapedText", "actualBoundingBox")
        end_value = enforce_unsigned_long(end, "ShapedText", "actualBoundingBox")
        return actual_bounding_box(self._layout, self._text_length(),
                                   start_value, end_value, "ShapedText",
                                   "actualBoundingBox")

    def fn_advanceToPosition(self, advance=MISSING, *_extra):
        if advance is MISSING:
            raise missing_error("ShapedText", "advanceToPosition", 1, 0,
                                constructor=False)
        value = strict_double(advance, "ShapedText", "advanceToPosition")
        if self._layout is None:
            return 0
        return int(self._layout.advance_to_position(value))

    def fn_positionToAdvance(self, position=MISSING, *_extra):
        if position is MISSING:
            raise missing_error("ShapedText", "positionToAdvance", 1, 0,
                                constructor=False)
        value = enforce_unsigned_long(position, "ShapedText", "positionToAdvance")
        total = self._text_length()
        if value > total:
            _raise_index_error("positionToAdvance", "ShapedText", "position",
                               value, total)
        if self._layout is None:
            return 0.0
        return float(self._layout.position_to_advance(value))
