"""Canvas text implementation."""

import struct

from ....idl import interface
from ....foundation.arguments import MISSING, missing_error
from .text_cluster import parse_text_cluster_options


def _float32(value):
    """Chrome hands TextMetrics fields out as the float Skia measured them at."""
    return struct.unpack("f", struct.pack("f", float(value)))[0]


@interface('TextMetrics', None)
class TextMetrics:
    """What ``measureText`` returns: the width, and the boxes that same run sits in.

    The fields follow Blink's ``TextMetrics`` over a ``ShapedText``: glyph ink and the
    face's own ascent/descent, the baselines relative to the captured textBaseline, and
    the em-height pair derived from the normalized typographic metrics.
    """

    def __init__(self, width=0.0, *, actual_left=0.0, actual_right=None,
                 actual_ascent=0.0, actual_descent=0.0,
                 font_ascent=0.0, font_descent=0.0,
                 hanging=0.0, alphabetic=0.0, ideographic=0.0,
                 em_ascent=0.0, em_descent=0.0,
                 shaped_text=None, baseline_y=0.0, **_):
        self._width = _float32(width)
        self._actual_left = _float32(actual_left)
        self._actual_right = _float32(width if actual_right is None else actual_right)
        self._actual_ascent = _float32(actual_ascent)
        self._actual_descent = _float32(actual_descent)
        self._font_ascent = _float32(font_ascent)
        self._font_descent = _float32(font_descent)
        self._hanging = _float32(hanging)
        self._alphabetic = _float32(alphabetic)
        self._ideographic = _float32(ideographic)
        self._em_ascent = _float32(em_ascent)
        self._em_descent = _float32(em_descent)
        self._shaped_text = shaped_text
        self._baseline_y = float(baseline_y)

    def get_width(self): return self._width
    def get_actualBoundingBoxLeft(self): return self._actual_left
    def get_actualBoundingBoxRight(self): return self._actual_right
    def get_actualBoundingBoxAscent(self): return self._actual_ascent
    def get_actualBoundingBoxDescent(self): return self._actual_descent
    def get_fontBoundingBoxAscent(self): return self._font_ascent
    def get_fontBoundingBoxDescent(self): return self._font_descent
    def get_emHeightAscent(self): return self._em_ascent
    def get_emHeightDescent(self): return self._em_descent
    def get_hangingBaseline(self): return self._hanging
    def get_alphabeticBaseline(self): return self._alphabetic
    def get_ideographicBaseline(self): return self._ideographic

    def _layout_and_total(self):
        from .shaped_text import utf16_length
        shaped = self._shaped_text
        layout = None if shaped is None else shaped._layout
        return shaped, layout, utf16_length(layout)

    def fn_getIndexFromOffset(self, offset=MISSING, *_extra):
        from .shaped_text import strict_double
        if offset is MISSING:
            raise missing_error("TextMetrics", "getIndexFromOffset", 1, 0,
                                constructor=False)
        value = strict_double(offset, "TextMetrics", "getIndexFromOffset")
        _shaped, layout, _total = self._layout_and_total()
        if layout is None:
            return 0
        return int(layout.advance_to_position(value))

    def fn_getSelectionRects(self, start=MISSING, end=MISSING, *_extra):
        from .shaped_text import enforce_unsigned_long, selection_rects
        if start is MISSING:
            raise missing_error("TextMetrics", "getSelectionRects", 2, 0,
                                constructor=False)
        if end is MISSING:
            raise missing_error("TextMetrics", "getSelectionRects", 2, 1,
                                constructor=False)
        start_value = enforce_unsigned_long(start, "TextMetrics", "getSelectionRects")
        end_value = enforce_unsigned_long(end, "TextMetrics", "getSelectionRects")
        _shaped, layout, total = self._layout_and_total()
        return selection_rects(layout, total, start_value, end_value,
                               "TextMetrics", "getSelectionRects")

    def fn_getActualBoundingBox(self, start=MISSING, end=MISSING, *_extra):
        from .shaped_text import actual_bounding_box, enforce_unsigned_long
        if start is MISSING:
            raise missing_error("TextMetrics", "getActualBoundingBox", 2, 0,
                                constructor=False)
        if end is MISSING:
            raise missing_error("TextMetrics", "getActualBoundingBox", 2, 1,
                                constructor=False)
        start_value = enforce_unsigned_long(start, "TextMetrics",
                                            "getActualBoundingBox")
        end_value = enforce_unsigned_long(end, "TextMetrics",
                                          "getActualBoundingBox")
        _shaped, layout, total = self._layout_and_total()
        return actual_bounding_box(layout, total, start_value, end_value,
                                   "TextMetrics", "getActualBoundingBox")

    def fn_getTextClusters(self, *args):
        from .shaped_text import enforce_unsigned_long, text_clusters
        shaped, layout, total = self._layout_and_total()
        if len(args) <= 1:
            options = (parse_text_cluster_options(args[0], "TextMetrics",
                                                  "getTextClusters")
                       if args else {})
            if layout is None or total == 0:
                return []
            return text_clusters(shaped, layout, total, 0, total, options,
                                 "TextMetrics", "getTextClusters", validate=True)
        start_value = enforce_unsigned_long(args[0], "TextMetrics",
                                            "getTextClusters")
        end_value = enforce_unsigned_long(args[1], "TextMetrics",
                                          "getTextClusters")
        options = (parse_text_cluster_options(args[2], "TextMetrics",
                                              "getTextClusters")
                   if len(args) >= 3 else {})
        return text_clusters(shaped, layout, total, start_value, end_value,
                             options, "TextMetrics", "getTextClusters",
                             validate=True)
