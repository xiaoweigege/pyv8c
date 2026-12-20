"""Canvas text implementation."""

import struct

from ....idl import interface


def _float32(value):
    """Chrome hands TextMetrics fields out as the float Skia measured them at."""
    return struct.unpack("f", struct.pack("f", float(value)))[0]


@interface('TextMetrics', None)
class TextMetrics:
    """What ``measureText`` returns: the width, and the boxes that same run sits in.

    ``actualBoundingBox`` is the run's ink and ``fontBoundingBox`` is the face's own ascent
    and descent, both taken from the face the width was measured with, so a page that reads
    them reads what this engine measured rather than a constant.

    The baselines follow the face: the hanging baseline is 0.8 of its ascent, the
    ideographic baseline comes from its BASE table when it has one, and the rest sits on
    the descent.  The em-height pair is not published in this Chrome version.
    """

    def __init__(self, width=0.0, *, actual_left=0.0, actual_right=None,
                 actual_ascent=0.0, actual_descent=0.0,
                 font_ascent=0.0, font_descent=0.0,
                 hanging=0.0, alphabetic=0.0, ideographic=0.0, **_):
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

    def get_width(self): return self._width
    def get_actualBoundingBoxLeft(self): return self._actual_left
    def get_actualBoundingBoxRight(self): return self._actual_right
    def get_actualBoundingBoxAscent(self): return self._actual_ascent
    def get_actualBoundingBoxDescent(self): return self._actual_descent
    def get_fontBoundingBoxAscent(self): return self._font_ascent
    def get_fontBoundingBoxDescent(self): return self._font_descent
    def get_emHeightAscent(self): return 0.0
    def get_emHeightDescent(self): return 0.0
    def get_hangingBaseline(self): return self._hanging
    def get_alphabeticBaseline(self): return self._alphabetic
    def get_ideographicBaseline(self): return self._ideographic
