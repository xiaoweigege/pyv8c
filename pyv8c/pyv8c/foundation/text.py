"""Shaping, font metrics and line breaking: the machine's half of text layout.

The CSS half -- which families a style asks for, how ``white-space`` treats a space,
where ``word-break`` adds an opportunity, how tall a line is -- lives in the layout layer.
"""
from __future__ import annotations

import math
import os
import re
import struct
import sys
import threading
import unicodedata
from dataclasses import dataclass

import uharfbuzz as hb
from uniseg.graphemecluster import grapheme_clusters
from uniseg.linebreak import line_break_units

from .logging import logger

__all__ = ["BreakPoint", "FontMetrics", "LineSpan", "ShapedRun", "breaks", "estimate",
           "graphemes", "hanging_baseline", "metrics", "next_line", "outline_x_bounds",
           "shape", "shape_selection", "wrap"]

#: Entries kept per cache; the oldest is dropped when a page reads more strings than this.
_CACHE_LIMIT = 512

_FACES: dict[tuple, object] = {}
_FONTS: dict[tuple, object] = {}
_RUNS: dict[tuple, "ShapedRun"] = {}
_METRICS: dict[tuple, "FontMetrics"] = {}
_BREAKS: dict[str, tuple["BreakPoint", ...]] = {}
_GRAPHEMES: dict[str, tuple[int, ...]] = {}
_COVERAGE: dict[tuple, bool] = {}
_AXES: dict[tuple[str, int], dict] = {}
_OUTLINES: dict[tuple, tuple[float, float]] = {}
_LOCK = threading.Lock()
# HarfBuzz faces are shared. Its lazy tables are not safe to fill from two threads.
_HB = threading.RLock()

#: ``hhea`` and ``OS/2`` field offsets, and the ``fsSelection`` bit asking for typo metrics.
_HHEA_ASCENDER, _HHEA_DESCENDER, _HHEA_LINE_GAP = 4, 6, 8
_OS2_SELECTION, _OS2_TYPO_ASCENDER, _OS2_TYPO_DESCENDER, _OS2_TYPO_LINE_GAP = 62, 68, 70, 72
_OS2_WIN_ASCENT, _OS2_WIN_DESCENT = 74, 76
_USE_TYPO_METRICS = 1 << 7


@dataclass(frozen=True)
class FontMetrics:
    """Extents from the baseline, in pixels: ``line_gap`` is the space between lines."""

    ascent: float
    descent: float
    line_gap: float = 0.0
    ideographic_baseline: float | None = None

    @property
    def height(self) -> float:
        return self.ascent + self.descent + self.line_gap


@dataclass(frozen=True)
class ShapedRun:
    """One string as the face drew it: ``clusters`` names the character behind each glyph."""

    text: str
    width: float
    glyphs: tuple[int, ...]
    clusters: tuple[int, ...]
    advances: tuple[float, ...]
    offsets: tuple[tuple[float, float], ...]
    extents: tuple[tuple[float, float, float, float], ...] = ()
    prefix: tuple[float, ...] = (0.0,)
    faces: tuple[tuple[str, int], ...] = ()
    face_spans: tuple[tuple[int, int, tuple[str, int]], ...] = ()
    bitmap: bool = False

    def advance_between(self, start: int, end: int) -> float:
        """The width of the characters ``[start, end)``, in one subtraction."""
        if not self.prefix:
            return 0.0
        start = max(0, min(int(start), len(self.prefix) - 1))
        end = max(start, min(int(end), len(self.prefix) - 1))
        return self.prefix[end] - self.prefix[start]


@dataclass(frozen=True)
class LineSpan:
    """One wrapped line: ``end`` excludes the spaces before the break, ``resume`` is past them."""

    start: int
    end: int
    advance: float
    resume: int = 0


@dataclass(frozen=True)
class BreakPoint:
    """An offset a line may end at; ``forced`` marks the ones a newline leaves."""

    offset: int
    forced: bool = False


def _remember(cache: dict, key, value):
    """Keep a value, dropping the oldest entry once the cache is full."""
    if len(cache) >= _CACHE_LIMIT:
        cache.pop(next(iter(cache)), None)
    cache[key] = value
    return value


def _face(path, index=0):
    """The ``hb.Face`` of one file and face index, read once; a failure is remembered."""
    key = (str(path), int(index))
    face = _FACES.get(key)
    if face is None and key not in _FACES:
        with _LOCK:
            face = _FACES.get(key)
            if face is None:
                try:
                    face = hb.Face(hb.Blob.from_file_path(str(path)), int(index))
                except Exception as exc:  # noqa: BLE001 - an unreadable face measures nothing
                    logger.debug("text: {} face {} could not be read: {}", path, index, exc)
                    _remember(_FACES, key, None)
                    return None
                _remember(_FACES, key, face)
    return face


def _font_axes(path, index) -> dict:
    """The face's variation axes, as tag -> (low, default, high) in user units."""
    key = (str(path), int(index))
    known = _AXES.get(key)
    if known is None:
        face = _face(path, index)
        fvar = _table(face, "fvar") if face is not None else b""
        axes = {}
        if len(fvar) >= 16:
            axes_offset = struct.unpack_from(">H", fvar, 4)[0]
            axis_count, axis_size = struct.unpack_from(">HH", fvar, 8)
            for axis in range(axis_count):
                offset = axes_offset + axis * axis_size
                if offset + 20 > len(fvar):
                    break
                tag = fvar[offset:offset + 4].decode("latin-1")
                low, default, high = struct.unpack_from(">iii", fvar, offset + 4)
                axes[tag] = (low / 65536.0, default / 65536.0, high / 65536.0)
        _AXES[key] = axes
        known = axes
    return known


def _has_css_weight_axis(path, index) -> bool:
    """Whether a face has a ``wght`` axis on the CSS 1..1000 scale."""
    axis = _font_axes(path, index).get("wght")
    return axis is not None and max(abs(value) for value in axis) > 9.0


def _font(path, index, size, weight=None, layout_units=False, svg_units=False):
    """An ``hb.Font`` at one size whose positions come back in pixels.

    Canvas uses font units for its floating-point measurements. Inline layout
    may request 26.6 coordinates to match the browser's LayoutUnit grid, while
    SVG geometry asks for Skia's 16.16 pixel advances.
    """
    face = _face(path, index)
    if face is None:
        return None
    key = (str(path), int(index), round(float(size), 4), weight, layout_units, svg_units)
    font = _FONTS.get(key)
    if font is None:
        font = hb.Font(face)
        hb.ot_font_set_funcs(font)
        font.scale = ((round(float(size) * 65536),) * 2 if svg_units
                      else (round(float(size) * 64),) * 2 if layout_units
                      else (face.upem, face.upem))
        variations = {}
        if weight is not None and _has_css_weight_axis(path, index):
            # A variable font's default axis can be Thin even when CSS requests
            # normal text. Static faces simply ignore an unknown axis, and a
            # legacy axis range (Skia's 0.48..3.2) is not a CSS weight.
            variations['wght'] = float(weight)
        optical = _font_axes(path, index).get('opsz')
        if optical is not None:
            # font-optical-sizing: auto maps opsz to the font size in pixels.
            low, _default, high = optical
            variations['opsz'] = min(max(float(size), low), high)
        if variations:
            font.set_variations(variations)
        _remember(_FONTS, key, font)
    return font


def shape(text, path, index=0, size=16.0, *, features=None, weight=None,
          layout_units=False, svg_units=False) -> ShapedRun:
    """``text`` as positioned glyphs in the face at *path*, or an empty run without one."""
    text = "" if text is None else str(text)
    key = (text, str(path), int(index), round(float(size), 4), weight, layout_units,
           svg_units, None if not features else tuple(sorted(features.items())))
    run = _RUNS.get(key)
    if run is not None:
        return run
    font = _font(path, index, size, weight, layout_units, svg_units)
    face = _face(path, index)
    if font is None or face is None:
        return ShapedRun(text, 0.0, (), (), (), ())
    with _HB:
        return _shape_locked(text, key, path, index, size, features, layout_units,
                             font, face, svg_units)


_SPACE_PIECES = re.compile(r" |[^ ]+")


def _is_rtl_text(text):
    """Whether the first strong character runs right-to-left."""
    for character in text:
        direction = unicodedata.bidirectional(character)
        if direction in ("R", "AL", "AN"):
            return True
        if direction == "L":
            return False
    return False


def _shape_locked(text, key, path, index, size, features, layout_units, font, face,
                  svg_units=False):
    pieces = [(match.start(), match.group()) for match in _SPACE_PIECES.finditer(text)]
    if len(pieces) > 1:
        # Blink does not apply kerning across a space; shaping each piece on its
        # own keeps pairs such as " W" and "T " at their unkerned advances.
        run = _shape_pieces_locked(text, path, index, size, features, layout_units,
                                   font, face, pieces, svg_units)
    else:
        run = _shape_buffer(text, path, index, size, features, layout_units,
                            font, face, svg_units)
    return _remember(_RUNS, key, run)


def _shape_pieces_locked(text, path, index, size, features, layout_units, font, face,
                         pieces, svg_units):
    ordered = list(reversed(pieces)) if _is_rtl_text(text) else pieces
    glyphs, clusters, advances, offsets, extents = [], [], [], [], []
    for start, piece_text in ordered:
        piece = _shape_buffer(piece_text, path, index, size, features, layout_units,
                              font, face, svg_units)
        glyphs.extend(piece.glyphs)
        clusters.extend(start + cluster for cluster in piece.clusters)
        advances.extend(piece.advances)
        offsets.extend(piece.offsets)
        extents.extend(piece.extents)
    bitmap = bool(_table(face, "sbix")) and bool(glyphs)
    return ShapedRun(text, sum(advances), tuple(glyphs), tuple(clusters), tuple(advances),
                     tuple(offsets), tuple(extents),
                     _prefix_widths(clusters, advances, len(text)),
                     ((str(path), int(index)),), (), bitmap)


def _shape_buffer(text, path, index, size, features, layout_units, font, face,
                  svg_units=False):
    buffer = hb.Buffer()
    buffer.add_str(text)
    buffer.guess_segment_properties()
    hb.shape(font, buffer, features)
    scale = 1 / 65536 if svg_units else 1 / 64 if layout_units else float(size) / face.upem
    bitmap_face = bool(_table(face, "sbix"))
    bitmap_advance = (float(round(metrics(path, index, size).ascent))
                      if bitmap_face and not svg_units else None)
    glyphs, clusters, advances, offsets, extents = [], [], [], [], []
    for info, position in zip(buffer.glyph_infos, buffer.glyph_positions):
        glyphs.append(int(info.codepoint))
        clusters.append(int(info.cluster))
        advance = position.x_advance * scale
        if bitmap_advance is not None and int(info.codepoint):
            # Color bitmap faces (Apple Color Emoji) advance by their rounded ascent.
            advance = bitmap_advance
        elif bitmap_face and svg_units and int(info.codepoint):
            # SVG text snaps color bitmap advances to half a pixel and keeps the
            # transform on the layout rather than on the font size.
            advance = round(advance * 2) / 2
        if os.name == "nt" and str(path).lower().endswith("cambria.ttc") and index == 1:
            # DirectWrite exposes Cambria Math's hinted advances at whole pixels.
            advance = float(round(advance))
        advances.append(advance)
        offsets.append((position.x_offset * scale, position.y_offset * scale))
        extents.append(_extent(font, int(info.codepoint), scale,
                               upem=None if (layout_units or svg_units) else face.upem,
                               size=None if (layout_units or svg_units) else size))
    # Layout reads extents from run.faces. This fast path is still one face;
    # leaving faces empty makes a profile family with no local file report none.
    return ShapedRun(text, sum(advances), tuple(glyphs), tuple(clusters), tuple(advances),
                     tuple(offsets), tuple(extents),
                     _prefix_widths(clusters, advances, len(text)),
                     ((str(path), int(index)),), (),
                     bitmap_face and bool(glyphs))


def _has_glyph(face_key, char) -> bool:
    """Whether a face draws a character, which is how a fallback run is chosen."""
    key = (face_key[0], face_key[1], char)
    known = _COVERAGE.get(key)
    if known is None:
        font = _font(face_key[0], face_key[1], 1.0)
        covered = False
        if font is not None:
            try:
                with _HB:
                    covered = bool(font.get_nominal_glyph(ord(char)))
            except Exception:  # noqa: BLE001 - a character no face can look up is not covered
                covered = False
        known = _remember(_COVERAGE, key, covered)
    return known


def shape_selection(text, faces, size=16.0, *, features=None, weight=None,
                    layout_units=False, svg_units=False,
                    text_presentation_faces=None) -> ShapedRun:
    """*text* drawn by the first of *faces* that has each character, runs shaped together.

    Consecutive characters resolving to one face are shaped as one piece, so kerning and
    ligatures still apply; the result is a single run whose advances are per character and
    can be wrapped as usual.  A CJK character in an Arial run is drawn by a CJK face rather
    than as a missing-glyph box.
    """
    text = "" if text is None else str(text)
    candidates = [(str(path), int(index)) for path, index in faces if path]
    text_candidates = ([(str(path), int(index)) for path, index in text_presentation_faces if path]
                       if text_presentation_faces is not None else candidates)
    if not text or not candidates:
        return ShapedRun(text, 0.0, (), (), (), ())
    variation = '\ufe0e' in text or '\ufe0f' in text
    if len(candidates) == 1 or (not variation and _has_every_glyph(candidates[0], text)):
        return shape(text, candidates[0][0], candidates[0][1], size,
                     features=features, weight=weight, layout_units=layout_units,
                     svg_units=svg_units)
    key = (text, tuple(candidates), tuple(text_candidates), round(float(size), 4), weight,
           layout_units, svg_units, None if not features else tuple(sorted(features.items())))
    known = _RUNS.get(key)
    if known is not None:
        return known
    groups: list[list] = []

    def clusters():
        position = 0
        for cluster in grapheme_clusters(text):
            yield position, cluster
            position += len(cluster)

    units = clusters()
    for position, char in units:
        chosen = candidates[0]
        base = next((value for value in char if value not in ('\ufe0e', '\ufe0f', '\u200d')), char[0])
        if '\ufe0f' in char:
            for candidate in candidates:
                face = _face(*candidate)
                if (face is not None and _has_glyph(candidate, base)
                        and any(_table(face, tag) for tag in ('COLR', 'CBDT', 'sbix', 'SVG '))):
                    chosen = candidate
                    break
            else:
                chosen = None
        else:
            chosen = None
        if chosen is None:
            choices = text_candidates if '\ufe0e' in char else candidates
            chosen = next((candidate for candidate in choices if _has_glyph(candidate, base)), candidates[0])
        if groups and groups[-1][1] == chosen:
            continue
        groups.append([position, chosen])
    glyphs: list[int] = []
    clusters: list[int] = []
    advances: list[float] = []
    offsets: list[tuple[float, float]] = []
    extents: list[tuple[float, float, float, float]] = []
    used: list[tuple[str, int]] = []
    face_spans = []
    bitmap = False
    for index, (start, candidate) in enumerate(groups):
        end = groups[index + 1][0] if index + 1 < len(groups) else len(text)
        piece = shape(text[start:end], candidate[0], candidate[1], size,
                      features=features, weight=weight, layout_units=layout_units,
                      svg_units=svg_units)
        bitmap = bitmap or piece.bitmap
        if candidate not in used:
            used.append(candidate)
        if piece.glyphs:
            face_spans.append((len(glyphs), len(glyphs) + len(piece.glyphs), candidate))
        piece_advances = piece.advances
        segment = text[start:end]
        if ('\u200d' in segment and len(piece_advances) > 1
                and len(list(grapheme_clusters(segment))) == 1):
            # A ZWJ emoji sequence is one cell even when its font shapes it
            # into several glyphs (Apple Color Emoji's couple sequence).
            piece_advances = (piece_advances[0],) + (0.0,) * (len(piece_advances) - 1)
        glyphs.extend(piece.glyphs)
        clusters.extend(start + cluster for cluster in piece.clusters)
        advances.extend(piece_advances)
        offsets.extend(piece.offsets)
        extents.extend(piece.extents)
    run = ShapedRun(text, sum(advances), tuple(glyphs), tuple(clusters), tuple(advances),
                    tuple(offsets), tuple(extents),
                    _prefix_widths(clusters, advances, len(text)), tuple(used), tuple(face_spans),
                    bitmap)
    return _remember(_RUNS, key, run)


def _has_every_glyph(face_key, text) -> bool:
    """Whether one face draws a whole string, which keeps the common case short."""
    return all(_has_glyph(face_key, char) for char in text)


def _extent(font, glyph, scale, *, upem=None, size=None):
    """One glyph's ink box as ``(left, top, right, bottom)`` pixels from the baseline."""
    try:
        with _HB:
            box = font.get_glyph_extents(glyph)
    except Exception:  # noqa: BLE001 - a glyph without outlines has no ink to report
        return (0.0, 0.0, 0.0, 0.0)
    if box is None:
        return (0.0, 0.0, 0.0, 0.0)
    if upem and size is not None:
        # Skia scales each normalized edge to pixels in float32; canvas ink
        # bounds read the box in that same precision.
        def scaled(units):
            normalized = struct.unpack('f', struct.pack('f', float(units) / float(upem)))[0]
            return struct.unpack('f', struct.pack('f', normalized * float(size)))[0]
        return (scaled(box.x_bearing), -scaled(box.y_bearing),
                scaled(box.x_bearing + box.width),
                -scaled(box.y_bearing + box.height))
    return (box.x_bearing * scale, -box.y_bearing * scale,
            (box.x_bearing + box.width) * scale,
            -(box.y_bearing + box.height) * scale)


class _OutlinePen:
    """Collects the coordinate pairs of a glyph outline from HarfBuzz."""

    __slots__ = ("points",)

    def __init__(self):
        self.points = []

    def _add(self, *args):
        numbers = []

        def flatten(value):
            if isinstance(value, (tuple, list)):
                for item in value:
                    flatten(item)
            else:
                numbers.append(float(value))

        for argument in args:
            flatten(argument)
        self.points.extend(zip(numbers[0::2], numbers[1::2]))

    def moveTo(self, *args): self._add(*args)
    def lineTo(self, *args): self._add(*args)
    def curveTo(self, *args): self._add(*args)
    def qCurveTo(self, *args): self._add(*args)
    def closePath(self, *_args): pass
    def endPath(self, *_args): pass


def outline_x_bounds(path, index, glyph, size, skew=0.0):
    """``(left, right)`` of a glyph's outline after a horizontal shear, in pixels.

    Chrome draws a synthetic oblique by shearing the outline (``x + 0.25 y``)
    when the requested slant has no face of its own.
    """
    key = (str(path), int(index), int(glyph), round(float(skew), 6))
    units = _OUTLINES.get(key)
    if units is None:
        font = _font(path, index, 1.0)
        face = _face(path, index)
        if font is None or face is None:
            return (0.0, 0.0)
        points = None
        try:
            with _HB:
                pen = _OutlinePen()
                font.draw_glyph_with_pen(int(glyph), pen)
                points = pen.points
        except Exception:  # noqa: BLE001 - a shaper without pens keeps the extent
            points = None
        if points:
            values = [x + skew * y for x, y in points]
            units = (min(values), max(values))
        else:
            box = font.get_glyph_extents(int(glyph))
            if box is None:
                units = (0.0, 0.0)
            else:
                xs = (box.x_bearing, box.x_bearing + box.width)
                ys = (box.y_bearing, box.y_bearing + box.height)
                corners = [x + skew * y for x in xs for y in ys]
                units = (min(corners), max(corners))
        units = _remember(_OUTLINES, key, units)
    factor = float(size) / float(_face(path, index).upem or 1000)
    return units[0] * factor, units[1] * factor


def _table(face, name):
    """A face's raw table as bytes, or empty bytes when it does not have one."""
    try:
        table = face.reference_table(name)
    except Exception:  # noqa: BLE001 - a missing table is not an error here
        return b""
    data = getattr(table, "data", None)
    if data is None:
        return b""
    return data if isinstance(data, bytes) else bytes(data)


def bitmap_strike_applies(path, index, size, chars):
    """Whether a Windows bitmap strike includes the nominal glyph range at this size."""
    if os.name != 'nt':
        return False
    face = _face(path, index)
    font = _font(path, index, size) if face is not None else None
    if font is None:
        return False
    table = _table(face, 'EBLC')
    if len(table) < 8:
        return False
    count = struct.unpack_from('>I', table, 4)[0]
    with _HB:
        glyphs = [font.get_nominal_glyph(ord(char)) for char in chars]
    if not glyphs or any(glyph is None for glyph in glyphs):
        return False
    ppem = math.floor(float(size) + 0.5)
    for i in range(count):
        offset = 8 + i * 48
        if offset + 48 > len(table):
            break
        first, last = struct.unpack_from('>HH', table, offset + 40)
        if table[offset + 45] == ppem and all(first <= glyph <= last for glyph in glyphs):
            return True
    return False


def text_control_width(path, index=0, size=16.0, columns=20):
    """Estimate Blink's text-field intrinsic width from a face's glyph metrics."""
    face = _face(path, index)
    if face is None or not face.upem:
        return None
    head = _table(face, "head")
    if len(head) < 44:
        return None
    x_min, x_max = struct.unpack_from(">hh", head, 36)[0], struct.unpack_from(">hh", head, 40)[0]
    average = shape('x', path, index, size).width
    if average <= 0:
        return None
    average = max(average, _rounded(average))
    maximum = _rounded(max(0, x_max - x_min) * float(size) / face.upem)
    return math.ceil(average * max(1, int(columns)) + max(0.0, maximum - average))


def _f32(value) -> float:
    """One IEEE single, the width Blink's Canvas text metrics compute them in."""
    return struct.unpack("f", struct.pack("f", float(value)))[0]


def hanging_baseline(ascent) -> float:
    """Blink reads the hanging baseline as 0.8 of the rounded ascent, in single precision."""
    return _f32(float(ascent) * 0.8)


def _fixed_16_16(value) -> float:
    """Skia stores a BASE-table baseline as a 16.16 fixed number, not a double."""
    scaled = float(value) * 65536.0
    rounded = math.floor(scaled + 0.5) if scaled >= 0 else math.ceil(scaled - 0.5)
    return rounded / 65536.0


def _ideographic_baseline(face, scale):
    """The face's ``ideo`` baseline in pixels, or ``None`` when its BASE table lacks one."""
    try:
        font = hb.Font(face)
        hb.ot_font_set_funcs(font)
        font.scale = (face.upem, face.upem)
        with _HB:
            units = font.get_layout_baseline("ideo", "ltr", "hani", "dflt")
    except Exception:  # noqa: BLE001 - a face without BASE falls back to its descent
        return None
    return None if units is None else _fixed_16_16(units * scale)


_FONT_NAMES: dict[tuple[str, int, int], str] = {}


def _font_name(path, index, name_id, fallback_id=4):
    """One spelling from the face's name table, cached by ``(face, name id)``."""
    key = (str(path), int(index), int(name_id))
    if key in _FONT_NAMES:
        return _FONT_NAMES[key]
    name = ""
    try:
        from . import system_fonts
        with open(path, "rb") as handle:
            for offset, face_index in system_fonts._faces(handle):
                if face_index == int(index):
                    names = system_fonts._names(handle, offset)
                    name = names.get(name_id) or names.get(fallback_id) or ""
                    break
    except Exception:  # noqa: BLE001 - a face we cannot name still measures by its tables
        name = ""
    _FONT_NAMES[key] = name
    return name


def _postscript_name(path, index):
    """The PostScript name of one face, for creating the same face through CoreText."""
    return _font_name(path, index, 6)


# Blink widens the ascent of three legacy macOS faces by 15% of their total height.
_HACKED_FAMILIES = frozenset(("Times", "Helvetica", "Courier"))


def _coretext_font(path, index, size):
    """``(ct, cf, font)`` for a face, or ``None`` when CoreText cannot open it."""
    if sys.platform != "darwin":
        return None
    import ctypes
    try:
        ct = ctypes.CDLL("/System/Library/Frameworks/CoreText.framework/CoreText")
        cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
        cf.CFStringCreateWithCString.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_uint32]
        cf.CFStringCreateWithCString.restype = ctypes.c_void_p
        cf.CFRelease.argtypes = [ctypes.c_void_p]
        ct.CTFontCreateWithName.argtypes = [ctypes.c_void_p, ctypes.c_double, ctypes.c_void_p]
        ct.CTFontCreateWithName.restype = ctypes.c_void_p
        name = _postscript_name(path, index)
        if not name:
            return None
        string = cf.CFStringCreateWithCString(None, name.encode("utf-8"), 0x08000100)
        font = ct.CTFontCreateWithName(string, float(size), None)
        cf.CFRelease(string)
        return (ct, cf, font) if font else None
    except Exception:  # noqa: BLE001 - a missing framework leaves the font's own tables
        return None


def _coretext_metrics(path, index, size):
    """CoreText's ascent, descent and leading in pixels, or ``None`` off macOS."""
    opened = _coretext_font(path, index, size)
    if opened is None:
        return None
    ct, cf, font = opened
    import ctypes
    try:
        for name in ("CTFontGetAscent", "CTFontGetDescent", "CTFontGetLeading"):
            function = getattr(ct, name)
            function.argtypes = [ctypes.c_void_p]
            function.restype = ctypes.c_double
        return (ct.CTFontGetAscent(font), ct.CTFontGetDescent(font), ct.CTFontGetLeading(font))
    except Exception:  # noqa: BLE001
        return None
    finally:
        cf.CFRelease(font)


_BITMAP_RECTS: dict = {}
_BITMAP_FACES: dict = {}


def bitmap_face(path, index):
    """Whether a face carries an ``sbix`` color-bitmap strike."""
    key = (str(path), int(index))
    known = _BITMAP_FACES.get(key)
    if known is None:
        face = _face(path, index)
        known = bool(face is not None and _table(face, "sbix"))
        _BITMAP_FACES[key] = known
    return known


def _coretext_glyph_bounds(path, index, size, glyph):
    """CoreText's glyph rectangle ``(x, y, width, height)``, or ``None`` off macOS."""
    key = (str(path), int(index), round(float(size), 4), int(glyph))
    known = _BITMAP_RECTS.get(key)
    if known is not None:
        return known
    opened = _coretext_font(path, index, size)
    if opened is None:
        return None
    import ctypes
    ct, cf, font = opened
    rect_bounds = None
    try:
        class CGPoint(ctypes.Structure):
            _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]

        class CGSize(ctypes.Structure):
            _fields_ = [("width", ctypes.c_double), ("height", ctypes.c_double)]

        class CGRect(ctypes.Structure):
            _fields_ = [("origin", CGPoint), ("size", CGSize)]

        ct.CTFontGetBoundingRectsForGlyphs.argtypes = [
            ctypes.c_void_p, ctypes.c_int, ctypes.POINTER(ctypes.c_uint16),
            ctypes.POINTER(CGRect), ctypes.c_long]
        ct.CTFontGetBoundingRectsForGlyphs.restype = CGRect
        box = ctypes.c_uint16(int(glyph))
        rect = CGRect()
        ct.CTFontGetBoundingRectsForGlyphs(font, 0, ctypes.byref(box), ctypes.byref(rect), 1)
        rect_bounds = (rect.origin.x, rect.origin.y, rect.size.width, rect.size.height)
    except Exception:  # noqa: BLE001 - a face without CoreText bounds keeps its glyph box
        rect_bounds = None
    finally:
        cf.CFRelease(font)
    if rect_bounds is not None:
        _remember(_BITMAP_RECTS, key, rect_bounds)
    return rect_bounds


def bitmap_glyph_rect(path, index, size, glyph):
    """The CoreText glyph rectangle for an sbix glyph, or ``None`` for other faces."""
    if not bitmap_face(path, index):
        return None
    return _coretext_glyph_bounds(path, index, size, glyph)


def bitmap_glyph_extent(path, index, size, glyph, advance):
    """Chrome's measured ink box of a color bitmap glyph, or ``None`` for other faces.

    Skia measures Apple Color Emoji from its bitmap strike, whose raster is padded a
    pixel beyond the glyph; the box is the CoreText glyph bounds expanded by one pixel.
    """
    face = _face(path, index)
    if face is None or not _table(face, "sbix"):
        return None
    key = (str(path), int(index), round(float(size), 4), int(glyph), round(float(advance), 4))
    known = _BITMAP_EXTENTS.get(key)
    if known is not None:
        return known
    bounds = _coretext_glyph_bounds(path, index, size, glyph)
    if bounds is None:
        return None
    _origin_x, origin_y, _width, height = bounds
    top = _rounded(origin_y + height) + 1.0
    bottom = _rounded(max(0.0, -origin_y)) + 1.0
    extent = (-1.0, top, float(advance) + 2.0, -(top + bottom))
    _BITMAP_EXTENTS[key] = extent
    return extent


_BITMAP_EXTENTS: dict = {}


def metrics(path, index=0, size=16.0, *, half_pixels=False) -> FontMetrics:
    """A face's extents at one size, as the platform's font stack hands them out.

    The ascent and descent are the face's typographic pair when ``OS/2`` asks for it
    (``fsSelection`` bit 7) and the Windows pair otherwise; the gap is what ``hhea``'s own
    spacing has left over that pair.  Each is then rounded to whole pixels: at 16px Arial is
    14 + 3 + 1 = 18 and Consolas 15 + 4 + 0 = 19, which is what a real Chrome reports.
    """
    key = (str(path), int(index), round(float(size), 4), bool(half_pixels))
    known = _METRICS.get(key)
    if known is not None:
        return known
    face = _face(path, index)
    if face is None:
        return FontMetrics(0.0, 0.0)
    scale = float(size) / float(face.upem or 1000)
    os2 = _table(face, "OS/2")
    hhea = _table(face, "hhea")
    ascent = descent = 0
    win_metrics = False
    typographic = (len(os2) >= _OS2_SELECTION + 2
                   and struct.unpack_from(">H", os2, _OS2_SELECTION)[0] & _USE_TYPO_METRICS)
    if typographic and len(os2) >= _OS2_TYPO_LINE_GAP + 2:
        ascent = struct.unpack_from(">h", os2, _OS2_TYPO_ASCENDER)[0]
        descent = -struct.unpack_from(">h", os2, _OS2_TYPO_DESCENDER)[0]
    elif len(os2) >= _OS2_WIN_DESCENT + 2:
        ascent = struct.unpack_from(">H", os2, _OS2_WIN_ASCENT)[0]
        descent = struct.unpack_from(">H", os2, _OS2_WIN_DESCENT)[0]
        win_metrics = bool(ascent or descent)
    hhea_ascent = hhea_descent = hhea_gap = 0
    if len(hhea) >= _HHEA_LINE_GAP + 2:
        hhea_ascent = struct.unpack_from(">h", hhea, _HHEA_ASCENDER)[0]
        hhea_descent = -struct.unpack_from(">h", hhea, _HHEA_DESCENDER)[0]
        hhea_gap = struct.unpack_from(">h", hhea, _HHEA_LINE_GAP)[0]
    if not ascent and hhea_ascent:
        ascent, descent = hhea_ascent, hhea_descent
    gap = max(0, (hhea_ascent + hhea_descent + hhea_gap) - (ascent + descent))
    if sys.platform == "darwin":
        # CoreText is the font stack Chrome measures with on macOS: its ascent and descent
        # (and the optical metrics of sbix emoji) are what fontBoundingBoxAscent reports.
        coretext = _coretext_metrics(path, index, size)
        if coretext is not None:
            ascent, descent, gap = coretext
            rounder = _rounded_half if half_pixels else _rounded
            rounded_ascent = rounder(max(0, ascent))
            rounded_descent = rounder(max(0, descent))
            if not half_pixels and _font_name(path, index, 1) in _HACKED_FAMILIES:
                # Chromium's FontMetrics::AscentDescentWithHacks adds
                # floorf((ascent + descent) * 0.15f + 0.5f) on macOS for these families.
                total = _f32(float(rounded_ascent + rounded_descent))
                rounded_ascent += math.floor(_f32(_f32(total * _f32(0.15)) + 0.5))
            found = FontMetrics(rounded_ascent, rounded_descent,
                                rounder(max(0, gap)), _ideographic_baseline(face, scale))
            if not found.height:
                return FontMetrics(0.0, 0.0)
            return _remember(_METRICS, key, found)
    found = FontMetrics(_rounded(max(0, ascent) * scale), _rounded(max(0, descent) * scale),
                        _rounded(max(0, gap) * scale), _ideographic_baseline(face, scale))
    if not found.height:
        return FontMetrics(0.0, 0.0)
    return _remember(_METRICS, key, found)


def _rounded(value) -> float:
    """A metric in whole pixels, half away from zero, the way the font stack rounds it."""
    return float(math.floor(value + 0.5))


def _rounded_half(value) -> float:
    """SVG text metrics snap to the nearest half pixel."""
    return math.floor(value * 2 + 0.5) / 2


def breaks(text) -> tuple[BreakPoint, ...]:
    """Where lines may end by UAX#14, end of text included, newlines marked forced."""
    text = "" if text is None else str(text)
    known = _BREAKS.get(text)
    if known is not None:
        return known
    points: list[BreakPoint] = []
    offset = 0
    for unit in line_break_units(text):
        offset += len(unit)
        points.append(BreakPoint(offset, unit.endswith(("\n", "\r"))))
    if not points or points[-1].offset != len(text):
        points.append(BreakPoint(len(text)))
    return _remember(_BREAKS, text, tuple(points))


def graphemes(text) -> tuple[int, ...]:
    """The offsets a grapheme cluster ends at: inside a word, but never inside a cluster."""
    text = "" if text is None else str(text)
    known = _GRAPHEMES.get(text)
    if known is not None:
        return known
    offset = 0
    ends: list[int] = []
    for cluster in grapheme_clusters(text):
        offset += len(cluster)
        ends.append(offset)
    return _remember(_GRAPHEMES, text, tuple(ends))


def _prefix_widths(clusters, advances, length) -> tuple[float, ...]:
    """``prefix[i]`` is the width of the first *i* characters, so a range is a subtraction."""
    widths: dict[int, float] = {}
    for cluster, advance in zip(clusters, advances):
        widths[cluster] = widths.get(cluster, 0.0) + advance
    total = 0.0
    prefix = [0.0] * (length + 1)
    for index in range(1, length + 1):
        total += widths.get(index - 1, 0.0)
        prefix[index] = total
    return tuple(prefix)


def _trimmed_end(text, start, end):
    """The offset a line really ends at, with the collapsible spaces before it removed."""
    while end > start and text[end - 1] in " \t\r\n":
        end -= 1
    return end


def next_line(run: ShapedRun, start: int, width: float, points) -> LineSpan | None:
    """The next line of *run* from *start*: the last opportunity that fits.

    If none fits, the first one ends the line and the piece sticks out.  A forced break ends
    the line wherever it falls; a trailing space is not counted into the line's width.
    """
    text = run.text
    if not text or start >= len(text):
        return None
    positions = sorted({point.offset for point in points if start < point.offset <= len(text)}
                       | {len(text)})
    forced = {point.offset for point in points if point.forced}
    chosen = None
    overflow = None
    for candidate in positions:
        end = _trimmed_end(text, start, candidate)
        if end <= start:
            # Only spaces lie before this opportunity: the line ends here and they go with it.
            chosen = (candidate, candidate)
            break
        if overflow is None:
            overflow = (candidate, end)
        if run.advance_between(start, end) > width:
            break
        chosen = (candidate, end)
        if candidate in forced:
            break
    if chosen is None:
        chosen = overflow
    if chosen is None:
        return None
    resume, end = chosen
    return LineSpan(start, end, run.advance_between(start, end), resume)


def wrap(run: ShapedRun, width: float, points) -> tuple[LineSpan, ...]:
    """Every line of *run* at one *width*: :func:`next_line` repeated until it is spent."""
    spans: list[LineSpan] = []
    start = 0
    while start < len(run.text):
        span = next_line(run, start, width, points)
        if span is None:
            break
        spans.append(span)
        start = span.resume if span.resume > start else span.end
        if start <= span.start:  # never loops on the spot, whatever a caller passes in
            break
    return tuple(spans)


def estimate(text, size=16.0) -> float:
    """A width for text no face could measure: the layout layer's only fallback."""
    return sum(size * (0.34 if ch in "ilI.,' !" else 0.56 if ord(ch) < 128 else 1.0)
               for ch in (text or ""))
