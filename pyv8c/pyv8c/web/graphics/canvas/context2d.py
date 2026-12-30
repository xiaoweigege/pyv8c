"""Canvas context2d implementation."""

import math
import struct
import re

from pyv8c import pyv8
from pyv8c._native import RasterCanvas

from ....idl import interface
from ....foundation.arguments import (MISSING, IdlArgumentError, boolean, dictionary,
                                      dom_string, is_nullish, missing_error, number, sequence)
from ...page_errors import IndexSizeError, PageTypeError
from .bitmap import (ImageData, bitmap_source_image, cpu_backed_image_source,
                     raster_size_supported, signature_error)
from .colors import (canvas_color, canvas_color_float, convert_rgba_space, number_text,
                     parse_color, serialize_color)
from .contexts import enum_error
from .float_surface import Float16Surface


def _raster_surface(width, height, settings):
    """Chrome's 2D canvas is GPU-backed unless willReadFrequently opts into CPU."""
    return RasterCanvas(width, height,
                        gpu=not bool(settings.get("willReadFrequently", False)))
from .gradient import CanvasGradient
from .text import TextMetrics
from .text_cluster import TextCluster, parse_text_cluster_options
from .shaped_text import ShapedText, enforce_unsigned_long, strict_double
from ..path import Path as _CanvasPath


_TEXT_BASELINES = frozenset(("alphabetic", "bottom", "hanging", "ideographic", "middle", "top"))


_TEXT_ALIGNS = frozenset(("center", "end", "left", "right", "start"))


_BASELINE_ANCHORS = {
    "alphabetic": "s",
    "bottom": "d",
    "hanging": "a",
    "ideographic": "d",
    "middle": "m",
    "top": "a",
}


_ALIGN_ANCHORS = {"center": "m", "end": "r", "left": "l", "right": "r", "start": "l"}


_GENERIC_FAMILIES = frozenset((
    "cursive", "emoji", "fangsong", "fantasy", "math", "monospace", "sans-serif",
    "serif", "system-ui", "ui-monospace", "ui-rounded", "ui-sans-serif", "ui-serif",
))


_SYSTEM_FONTS = {
    "caption": "16px Arial",
    "icon": "16px Arial",
    "message-box": "16px Arial",
    "menu": '12px "Microsoft YaHei UI"',
    "small-caption": '12px "Microsoft YaHei UI"',
    "status-bar": '12px "Microsoft YaHei UI"',
}

def _quote_family_name(name):
    return '"%s"' % name.replace("\\", "\\\\").replace('"', '\\"')


def _serialize_families(families, *, chrome=False):
    """Serialize parsed `(name, quoted)` families for storage or the `ctx.font` getter."""
    parts = []
    for name, quoted in families:
        named = name.lower() in _GENERIC_FAMILIES
        plain = re.fullmatch(r"[A-Za-z_][A-Za-z0-9_-]*", name) is not None
        if chrome:
            if named and not quoted:
                parts.append(name)
            elif plain and not (named and quoted):
                parts.append(name)
            else:
                parts.append(_quote_family_name(name))
        else:
            parts.append(_quote_family_name(name) if quoted else name)
    return ", ".join(parts)



_COMPOSITE_OPERATIONS = frozenset((
    "clear", "copy", "source-over", "source-in", "source-out", "source-atop",
    "destination-over", "destination-in", "destination-out", "destination-atop", "xor",
    "lighter"))


_BLEND_OPERATIONS = frozenset((
    "normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge",
    "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation",
    "color", "luminosity"))


_FILTER_FUNCTIONS = frozenset((
    "blur", "brightness", "contrast", "drop-shadow", "grayscale", "hue-rotate", "invert",
    "opacity", "saturate", "sepia"))


_CANVAS_IMAGE_SOURCE = ("CSSImageValue or HTMLImageElement or SVGImageElement or HTMLVideoElement"
                        " or HTMLCanvasElement or ImageBitmap or OffscreenCanvas or VideoFrame")


_IDENTITY = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)


def _multiply_2d(left, right):
    """Postmultiply Canvas's affine transform, in (a, b, c, d, e, f) order."""
    a, b, c, d, e, f = left
    x, y, z, w, tx, ty = right
    return (a*x + c*y, b*x + d*y, a*z + c*w, b*z + d*w,
            a*tx + c*ty + e, b*tx + d*ty + f)


def _parses_as_filter(text):
    """Whether CSS would take this ``filter`` value as a filter list."""
    value = text.strip()
    if value == "none":
        return True
    if value.lower() in ("inherit", "initial", "unset", "revert", "revert-layer"):
        return False
    if not value or not value.endswith(")") or value.count("(") != value.count(")"):
        return False
    for entry in value.split(")")[:-1]:
        name, _, arguments = entry.partition("(")
        if name.strip().lower() not in _FILTER_FUNCTIONS or not arguments.strip():
            return False
    return True


def _is_canvas_image_source(value):
    """Whether ``drawImage`` may take this value; only the canvas ones can also be read."""
    return type(value).__name__ in ("HTMLCanvasElement", "OffscreenCanvas", "HTMLImageElement",
                                    "SVGImageElement", "HTMLVideoElement", "ImageBitmap",
                                    "VideoFrame")



def _float32(value):
    """Round to the float Skia and Blink keep glyph boxes in."""
    return struct.unpack("f", struct.pack("f", float(value)))[0]


def _glyph_advance_raw(advance):
    """HarfBuzz's 16.16 advance from Skia's float width, as Blink sees it."""
    return int(_float32(_float32(advance) * 65536.0))


@interface('CanvasRenderingContext2D', None)

class CanvasRenderingContext2D:
    #: Chrome's ``2d`` context also carries ``lineWidth``, ``globalAlpha``, ``miterLimit``,
    #: ``lineDashOffset``, ``imageSmoothingEnabled`` and the three ``shadow*``; the baseline is
    #: missing that mixin, and the engine rejects a declaration that contradicts it, so the fix
    #: is a regenerated document (``tools/extract_idl.py``, needs ``CHROMIUM_ROOT``).

    def __init__(self, canvas, settings=None):
        self._canvas = canvas; self._fill = "#000000"; self._stroke = "#000000"; self._font = "10px sans-serif"
        self._baseline = "alphabetic"
        self._align = "start"
        #: The two line-joining state attributes the IDL declares; Chrome's
        #: defaults are "butt" and "miter" and invalid assignments are ignored.
        self._line_cap = "butt"
        self._line_join = "miter"
        self._line_width = 1.0
        self._miter_limit = 10.0
        self._line_dash_offset = 0.0
        #: The rest of the IDL-declared 2D state Chrome answers on a fresh context.
        self._direction = "inherit"
        self._smoothing_quality = "low"
        self._image_smoothing = True
        self._line_dash = []
        self._path = _CanvasPath(); self._stack = []
        self._composite = "source-over"; self._filter = "none"
        self._global_alpha = 1.0
        self._transform = _IDENTITY
        self._shadow = "rgba(0, 0, 0, 0)"
        self._shadow_rgba = (0, 0, 0, 0)
        self._shadow_blur = 0.0
        self._shadow_offset_x = 0.0
        self._shadow_offset_y = 0.0
        #: The options ``getContext('2d', ...)`` was given, for ``getContextAttributes``.
        self._creation = dict(settings or {})
        width, height = canvas._width, canvas._height
        if raster_size_supported(width, height):
            if self._color_type() == "float16":
                self._surface = Float16Surface(width, height)
            else:
                self._surface = _raster_surface(width, height, self._creation)
        else:
            self._surface = None

    def _color_space(self):
        return str(self._creation.get("colorSpace", "srgb"))

    def _color_type(self):
        return str(self._creation.get("colorType", "unorm8"))

    def _image_data_settings(self, settings):
        color_space, pixel_format = self._color_space(), "rgba-unorm8"
        if settings is MISSING or is_nullish(settings):
            return color_space, pixel_format
        options = dictionary(settings)
        if "colorSpace" in options:
            value = str(dom_string(options["colorSpace"]))
            if value not in ("srgb", "display-p3"):
                raise enum_error(type(self).__name__, "getImageData", value,
                                 "PredefinedColorSpace")
            color_space = value
        if "pixelFormat" in options:
            value = str(dom_string(options["pixelFormat"]))
            if value not in ("rgba-unorm8", "rgba-float16"):
                raise enum_error(type(self).__name__, "getImageData", value,
                                 "ImageDataPixelFormat")
            pixel_format = value
        return color_space, pixel_format

    def _brush(self, style):
        if not isinstance(style, CanvasGradient):
            return canvas_color(style, self._color_space()), None
        return (0, 0, 0, 0), (style._coordinates, style._stops, _IDENTITY)

    def _stroke_state(self):
        return (self._line_cap, self._line_join, self._line_dash,
                self._line_width, self._miter_limit, self._line_dash_offset)

    def _shadow_state(self):
        if self._shadow_rgba[3] == 0:
            return None
        return (self._shadow_rgba, self._shadow_blur,
                self._shadow_offset_x, self._shadow_offset_y)

    def _reset(self):
        self.__init__(self._canvas, self._creation)
    def get_canvas(self): return self._canvas
    def get_fillStyle(self): return self._fill
    def set_fillStyle(self, v): self._fill = v if isinstance(v, CanvasGradient) else str(v)
    def get_strokeStyle(self): return self._stroke
    def set_strokeStyle(self, v): self._stroke = v if isinstance(v, CanvasGradient) else str(v)
    def get_font(self):
        """Chrome's serialization: ``14px "Arial"`` reads back as ``14px Arial``."""
        from ...dom.font_measurement import parse_family_list
        style = self._font_style()
        parts = []
        if style["font-style"] != "normal":
            parts.append(style["font-style"])
        if style["font-weight"] != "400":
            parts.append("bold" if style["font-weight"] == "700" else style["font-weight"])
        # Chrome keeps the full-precision size for shaping and prints six significant digits.
        size = float(str(style["font-size"])[:-2])
        parts.append(f"{size:.6g}px")
        families = _serialize_families(parse_family_list(style["font-family"]), chrome=True)
        parts.append(families or "sans-serif")
        return " ".join(parts)
    def set_font(self, v):
        """CSS's font shorthand: system keywords resolve, unparseable values are ignored."""
        text = str(v).strip()
        keyword = text.lower()
        if keyword in _SYSTEM_FONTS:
            self._font = _SYSTEM_FONTS[keyword]
            return
        if not re.search(r"[0-9]*\.?[0-9]+\s*(px|pt|em|rem|%)", text, re.I):
            # Chrome keeps the previous font when the value is not a valid shorthand.
            return
        self._font = text
    def get_textBaseline(self): return self._baseline
    def set_textBaseline(self, value):
        value = str(dom_string(value))
        if value in _TEXT_BASELINES:
            self._baseline = value
    def get_textAlign(self): return self._align
    def set_textAlign(self, value):
        value = str(dom_string(value))
        if value in _TEXT_ALIGNS:
            self._align = value
    def get_lineCap(self): return self._line_cap
    def set_lineCap(self, value):
        value = str(dom_string(value))
        if value in ("butt", "round", "square"):
            self._line_cap = value
    def get_lineJoin(self): return self._line_join
    def set_lineJoin(self, value):
        value = str(dom_string(value))
        if value in ("miter", "round", "bevel"):
            self._line_join = value
    def get_direction(self): return self._direction
    def set_direction(self, value):
        value = str(dom_string(value))
        if value in ("ltr", "rtl", "inherit"):
            self._direction = value
    def get_imageSmoothingQuality(self): return self._smoothing_quality
    def set_imageSmoothingQuality(self, value):
        value = str(dom_string(value))
        if value in ("low", "medium", "high"):
            self._smoothing_quality = value
    def fn_setLineDash(self, segments=MISSING, *_extra):
        """Store the dash pattern.  V8 hands the sequence over as a JSObject, so
        ``sequence()`` is the framework's iterator-aware conversion (a plain
        isinstance check silently saw one opaque object).  Non-finite and
        negative entries are dropped rather than inventing an exception path.
        """
        if segments is MISSING:
            self._line_dash = []
            return None
        values = sequence(segments, convert=lambda item: float(number(item)))
        self._line_dash = [v for v in values if math.isfinite(v) and v >= 0]
        return None
    def fn_getLineDash(self, *_extra):
        return list(self._line_dash)
    def _text_anchor(self):
        """The raster anchor corresponding to the current alignment and baseline."""
        return (_ALIGN_ANCHORS.get(self._align, "l")
                + _BASELINE_ANCHORS.get(self._baseline, "s"))
    def _font_style(self):
        """The style this context's ``font`` asks for, as the layout layer reads one.

        A canvas font is CSS's shorthand: optional slant and weight, a size, the family list.
        """
        text = str(self._font or "")
        match = re.search(r"([0-9]*\.?[0-9]+)\s*(px|pt)", text, re.I)
        size = float(match.group(1)) if match else 10.0
        if match and (match.group(2) or "").lower() == "pt":
            size *= 96 / 72
        from ...dom.font_measurement import parse_family_list
        words = [word.lower() for word in (text[:match.start()] if match else "").split()]
        names = text[match.end():] if match else ""
        families = parse_family_list(names)
        # Chrome serializes the weight it was given: ``900`` stays ``900``, ``bold`` is 700.
        numeric = next((int(word) for word in words
                        if word.isdigit() and 1 <= int(word) <= 1000), None)
        return {
            "font-size": f"{size:.17g}px",
            "font-family": (_serialize_families(families)
                            if families else "sans-serif"),
            "font-weight": (str(numeric) if numeric is not None
                            else ("700" if "bold" in words or "bolder" in words else "400")),
            "font-style": "italic" if ("italic" in words or "oblique" in words) else "normal",
        }

    def fn_getImageData(self, x=MISSING, y=MISSING, sw=MISSING, sh=MISSING,
                        settings=MISSING, *_extra):
        """The pixels of one rectangle, transparent black outside the canvas."""
        for position, value in enumerate((x, y, sw, sh)):
            if value is MISSING:
                raise missing_error('CanvasRenderingContext2D', 'getImageData', 4, position,
                                    constructor=False)
        color_space, pixel_format = self._image_data_settings(settings)
        left, top = int(math.floor(float(x))), int(math.floor(float(y)))
        width, height = int(float(sw)), int(float(sh))
        if width < 0 or height < 0:
            from ...page_errors import IndexSizeError
            raise IndexSizeError(
                "Failed to execute 'getImageData' on 'CanvasRenderingContext2D':"
                " The source width or height is negative.")
        inside = not (self._surface is None or left >= self._canvas._width
                      or top >= self._canvas._height or left + width <= 0 or top + height <= 0)
        if isinstance(self._surface, Float16Surface):
            values = (self._surface.read(left, top, width, height) if inside
                      else [0.0] * (4 * width * height))
            values = convert_rgba_space(values, self._color_space(), color_space)
            if pixel_format == "rgba-float16":
                return ImageData(values, width, height, color_space=color_space,
                                 pixel_format=pixel_format)
            pixels = bytes(int(math.floor(max(0.0, min(1.0, value)) * 255 + 0.5))
                           for value in values)
            return ImageData(pixels, width, height, color_space=color_space,
                             pixel_format=pixel_format)
        if inside:
            pixels = self._surface.read(left, top, width, height)
        else:
            pixels = bytes(4 * width * height)
        if color_space != self._color_space():
            values = convert_rgba_space([value / 255 for value in pixels],
                                        self._color_space(), color_space)
            pixels = bytes(int(math.floor(max(0.0, min(1.0, value)) * 255 + 0.5))
                           for value in values)
        if pixel_format == "rgba-float16":
            values = [value / 255 for value in pixels]
            return ImageData(values, width, height, color_space=color_space,
                             pixel_format=pixel_format)
        return ImageData(pixels, width, height, color_space=color_space,
                         pixel_format=pixel_format)

    def fn_createImageData(self, width=MISSING, height=MISSING, *_extra):
        interface = 'CanvasRenderingContext2D'
        if width is MISSING:
            raise missing_error(interface, 'createImageData', 1, 0, constructor=False)
        if isinstance(width, ImageData):
            w, h = width._width, width._height
        else:
            if height is MISSING:
                raise missing_error(interface, 'createImageData', 2, 1, constructor=False)
            w, h = abs(int(float(number(width)))), abs(int(float(number(height))))
        if w == 0 or h == 0:
            raise IndexSizeError(
                "Failed to execute 'createImageData' on 'CanvasRenderingContext2D':"
                " The source width or height is 0.")
        return ImageData(bytes(4 * w * h), w, h)

    def fn_putImageData(self, data=MISSING, dx=MISSING, dy=MISSING, *dirty):
        interface = 'CanvasRenderingContext2D'
        for index, value in enumerate((data, dx, dy)):
            if value is MISSING:
                raise missing_error(interface, 'putImageData', 3, index, constructor=False)
        if not isinstance(data, ImageData):
            raise IdlArgumentError(
                "Failed to execute 'putImageData' on 'CanvasRenderingContext2D':"
                " parameter 1 is not of type 'ImageData'.")
        if self._surface is None:
            return
        width, height = data._width, data._height
        x, y = int(float(number(dx))), int(float(number(dy)))
        left, top, right, bottom = 0, 0, width, height
        if len(dirty) >= 4:
            sx, sy, sw, sh = (int(float(number(value))) for value in dirty[:4])
            if sw < 0: sx, sw = sx + sw, -sw
            if sh < 0: sy, sh = sy + sh, -sh
            left, top = max(0, sx), max(0, sy)
            right, bottom = min(width, sx + sw), min(height, sy + sh)
        if (right <= left or bottom <= top or x + right <= 0 or y + bottom <= 0
                or x + left >= self._canvas._width or y + top >= self._canvas._height):
            return
        if data._pixel_format == "rgba-float16":
            pixels = [float(data._data[index]) for index in range(4 * width * height)]
            if not isinstance(self._surface, Float16Surface):
                pixels = bytes(int(math.floor(max(0.0, min(1.0, value)) * 255 + 0.5))
                               for value in pixels)
        else:
            pixels = bytes(int(data._data[index]) for index in range(4 * width * height))
        self._surface.write((x + left, y + top), (width, height), pixels,
                            (left, top, right, bottom))

    def _device(self, x, y):
        """A user-space point in device space, through the current transform."""
        a, b, c, d, e, f = self._transform
        return (a * float(x) + c * float(y) + e, b * float(x) + d * float(y) + f)

    def _draw_rectangle(self, x, y, width, height, style, blend, stroke=None):
        if self._surface is None:
            return
        x, y, width, height = map(float, (x, y, width, height))
        if not all(map(math.isfinite, (x, y, width, height))):
            return
        left, right = sorted((x, x + width))
        top, bottom = sorted((y, y + height))
        if (isinstance(self._surface, Float16Surface)
                and not isinstance(style, CanvasGradient)
                and stroke is None and self._shadow_state() is None):
            rgba = canvas_color_float(style, self._color_space())
            self._surface.draw_solid_rect((left, top, right, bottom), self._transform,
                                          rgba, blend, self._global_alpha)
            return
        rgba, gradient = self._brush(style)
        self._surface.draw_rect((left, top, right, bottom), self._transform,
                                rgba, gradient, blend, stroke,
                                self._shadow_state(), self._global_alpha)

    def fn_fillRect(self, x=0, y=0, w=0, h=0, *_):
        self._draw_rectangle(x, y, w, h, self._fill, self._composite)

    def fn_clearRect(self, x=0, y=0, w=0, h=0, *_):
        self._draw_rectangle(x, y, w, h, "transparent", "clear")

    def _draw_text(self, text, x, y, style, stroke=None, max_width=MISSING):
        if self._surface is None:
            return
        text, x, y = str(text), float(x), float(y)
        if max_width is MISSING or max_width is pyv8.Undefined:
            limit = None
        else:
            limit = float(number(max_width))
            if not math.isfinite(limit) or limit <= 0.0:
                return
        if not text or not math.isfinite(x) or not math.isfinite(y):
            return
        from ...dom import font_measurement
        from ....foundation.environment import environment_of
        font_style = self._font_style()
        environment = environment_of(getattr(self._canvas, "_services", None))
        size = font_measurement._canvas_font_size(font_style)
        run, record = font_measurement._shaped(text, font_style, environment, size=size)
        path = font_measurement._face_path(record) if record is not None else None
        index = getattr(record, "index", 0)
        shaped = None
        if run is not None and run.faces:
            from ....foundation import text as text_engine
            pen, positions = 0.0, []
            for advance, (offset_x, offset_y) in zip(run.advances, run.offsets):
                positions.append((pen + offset_x, -offset_y))
                pen += advance
            spans = run.face_spans or ((0, len(run.glyphs), run.faces[0]),)
            draw_runs = []
            for start, end, face in spans:
                span_glyphs = run.glyphs[start:end]
                span_positions = positions[start:end]
                if not text_engine.bitmap_face(face[0], face[1]):
                    draw_runs.append((face, list(span_glyphs), list(span_positions), size))
                    continue
                for glyph, (pos_x, pos_y) in zip(span_glyphs, span_positions):
                    glyph_size = size
                    if glyph:
                        rect = text_engine.bitmap_glyph_rect(face[0], face[1], size, glyph)
                        if rect is not None:
                            origin_x, origin_y, width, _height = rect
                            effective = math.floor(width + 0.5)
                            if effective > 0:
                                glyph_size = float(effective)
                            pos_x += math.floor(origin_x + 0.5)
                            pos_y -= math.floor(origin_y + 0.5)
                    if (draw_runs and draw_runs[-1][0] == face
                            and draw_runs[-1][3] == glyph_size):
                        draw_runs[-1][1].append(glyph)
                        draw_runs[-1][2].append((pos_x, pos_y))
                    else:
                        draw_runs.append((face, [glyph], [(pos_x, pos_y)], glyph_size))
            shaped = (pen, draw_runs)
        transform = self._transform
        if limit is not None and run is not None:
            total = sum(_glyph_advance_raw(advance) for advance in run.advances)
            width = _float32(_float32(max(total, 0)) / 65536.0)
            if width > limit:
                scale = limit / width
                scaled_x = x / scale
                if (not math.isfinite(scale) or scale <= 0.0
                        or not math.isfinite(scaled_x)):
                    return
                # Blink scales the canvas around the origin, then compensates the
                # text position so the alignment anchor stays fixed.
                x = scaled_x
                transform = _multiply_2d(transform, (scale, 0.0, 0.0, 1.0, 0.0, 0.0))
        rgba, gradient = self._brush(style)
        self._surface.draw_text(text, (x, y), transform, (str(path or ""), index, size),
                                tuple(self._text_anchor()), rgba, gradient, self._composite,
                                stroke, shaped, self._shadow_state(), self._global_alpha)

    def fn_fillText(self, text='', x=0, y=0, max_width=MISSING, *_extra):
        self._draw_text(text, x, y, self._fill, max_width=max_width)

    def fn_strokeText(self, text='', x=0, y=0, max_width=MISSING, *_extra):
        self._draw_text(text, x, y, self._stroke, self._stroke_state(),
                        max_width=max_width)

    def _resolved_direction(self):
        if self._direction in ("ltr", "rtl"):
            return self._direction
        canvas = self._canvas
        try:
            from ..css.cascade import computed_style
            style = computed_style(canvas)
            value = str(style.get("direction", "ltr")).strip().lower()
            if value in ("ltr", "rtl"):
                return value
        except Exception:
            pass
        document = getattr(canvas, "ownerDocument", None)
        root = document.get_documentElement() if document is not None else None
        if root is not None:
            value = str(root.attributes.get("dir", "")).strip().lower()
            if value in ("ltr", "rtl"):
                return value
        return "ltr"

    def _current_text_layout(self, text):
        from ...dom import font_measurement
        from ....foundation.environment import environment_of
        from .text_layout import TextLayout
        style = self._font_style()
        environment = environment_of(getattr(self._canvas, "_services", None))
        size = font_measurement._canvas_font_size(style)
        return TextLayout(str(text), style, environment, size,
                          align=self._align, baseline=self._baseline,
                          direction=self._resolved_direction())

    def _layout_draw_data(self, layout, start, end):
        """Glyph runs for a shaped subrange, positioned from its visual left."""
        from ....foundation import text as text_engine
        selected = [glyph for glyph in layout.glyphs
                    if glyph.cluster_start < end and glyph.cluster_end > start]
        if not selected:
            return 0.0, 0.0, []
        size = layout.size
        minimum = min(glyph.pen_float for glyph in selected)
        entries = [(glyph,
                    glyph.pen_float - minimum + glyph.offset[0],
                    -glyph.offset[1]) for glyph in selected]
        blocks = []
        for glyph, pos_x, pos_y in entries:
            if blocks and blocks[-1][0] == glyph.face:
                blocks[-1][1].append((glyph, pos_x, pos_y))
            else:
                blocks.append((glyph.face, [(glyph, pos_x, pos_y)]))
        draw_runs = []
        for face, items in blocks:
            if not text_engine.bitmap_face(face[0], face[1]):
                draw_runs.append((face, [glyph.glyph for glyph, _, _ in items],
                                  [(pos_x, pos_y) for _, pos_x, pos_y in items],
                                  size))
                continue
            for glyph, pos_x, pos_y in items:
                glyph_size = size
                code = glyph.glyph
                if code:
                    rect = text_engine.bitmap_glyph_rect(face[0], face[1], size, code)
                    if rect is not None:
                        origin_x, origin_y, width, _height = rect
                        effective = math.floor(width + 0.5)
                        if effective > 0:
                            glyph_size = float(effective)
                        pos_x += math.floor(origin_x + 0.5)
                        pos_y -= math.floor(origin_y + 0.5)
                if (draw_runs and draw_runs[-1][0] == face
                        and draw_runs[-1][3] == glyph_size):
                    draw_runs[-1][1].append(code)
                    draw_runs[-1][2].append((pos_x, pos_y))
                else:
                    draw_runs.append((face, [code], [(pos_x, pos_y)], glyph_size))
        raw = sum(glyph.advance_raw for glyph in selected)
        width = _float32(_float32(max(raw, 0)) / 65536.0)
        pen = sum(glyph.advance for glyph in selected)
        return width, pen, draw_runs

    def _draw_layout_range(self, layout, x, y, style, stroke, align, baseline,
                           start, end, direction_override=None):
        if self._surface is None or layout is None:
            return
        x, y = float(x), float(y)
        if not math.isfinite(x) or not math.isfinite(y):
            return
        width, pen, draw_runs = self._layout_draw_data(layout, start, end)
        direction = (direction_override if direction_override is not None
                     else self._resolved_direction())
        if align == "start":
            align = "right" if direction == "rtl" else "left"
        elif align == "end":
            align = "left" if direction == "rtl" else "right"
        location_x = x
        if align == "center":
            location_x = _float32(location_x - width / 2.0)
        elif align == "right":
            location_x = _float32(location_x - width)
        location_y = _float32(y + layout.baseline_offset(baseline))
        face = layout.primary_face
        path, index = (face[0], face[1]) if face else ("", 0)
        rgba, gradient = self._brush(style)
        self._surface.draw_text(layout.text, (location_x, location_y),
                                self._transform, (str(path or ""), int(index),
                                                  layout.size),
                                ('l', 's'), rgba, gradient, self._composite,
                                stroke, (pen, draw_runs), self._shadow_state(),
                                self._global_alpha)

    def fn_shapeText(self, text=MISSING, *_extra):
        interface_name = type(self).__name__
        if text is MISSING:
            raise missing_error(interface_name, 'shapeText', 1, 0, constructor=False)
        layout = self._current_text_layout(str(dom_string(text)))
        return ShapedText(layout)

    def _glyph_run_argument(self, value, member, position=1):
        interface_name = type(self).__name__
        from ....foundation.arguments import interface_value
        return interface_value(value, 'GlyphRun', interface_name, member, position)

    def _draw_glyph_run(self, glyph_run, x, y, stroke=None):
        shaped = glyph_run._shaped_text
        layout = shaped._layout if shaped is not None else None
        if layout is None:
            return
        self._draw_layout_range(layout, glyph_run._x + x, glyph_run._y + y,
                                self._fill if stroke is None else self._stroke,
                                stroke, 'left', layout.baseline,
                                glyph_run._start, glyph_run._end,
                                direction_override=layout.base_direction)

    def fn_fillGlyphRun(self, glyphRun=MISSING, x=MISSING, y=MISSING, *_extra):
        interface_name = type(self).__name__
        for position, value in enumerate((glyphRun, x, y)):
            if value is MISSING:
                raise missing_error(interface_name, 'fillGlyphRun', 3, position,
                                    constructor=False)
        run = self._glyph_run_argument(glyphRun, 'fillGlyphRun')
        xs = strict_double(x, interface_name, 'fillGlyphRun')
        ys = strict_double(y, interface_name, 'fillGlyphRun')
        self._draw_glyph_run(run, xs, ys)

    def fn_strokeGlyphRun(self, glyphRun=MISSING, x=MISSING, y=MISSING, *_extra):
        interface_name = type(self).__name__
        for position, value in enumerate((glyphRun, x, y)):
            if value is MISSING:
                raise missing_error(interface_name, 'strokeGlyphRun', 3, position,
                                    constructor=False)
        run = self._glyph_run_argument(glyphRun, 'strokeGlyphRun')
        xs = strict_double(x, interface_name, 'strokeGlyphRun')
        ys = strict_double(y, interface_name, 'strokeGlyphRun')
        self._draw_glyph_run(run, xs, ys, self._stroke_state())

    def _glyph_run_sequence(self, glyph_runs, member):
        interface_name = type(self).__name__
        from ....foundation.arguments import IdlArgumentError, interface_value
        def convert(item):
            try:
                return interface_value(item, 'GlyphRun', interface_name, member, 1)
            except IdlArgumentError as exc:
                raise PageTypeError(
                    f"Failed to execute '{member}' on '{interface_name}':"
                    " Failed to convert value to 'GlyphRun'.") from exc
        try:
            return sequence(glyph_runs, convert=convert)
        except IdlArgumentError as exc:
            if str(exc).startswith(f"Failed to execute '{member}'"):
                raise
            raise PageTypeError(
                f"Failed to execute '{member}' on '{interface_name}': {exc}") from exc

    def fn_fillGlyphRuns(self, glyphRuns=MISSING, x=MISSING, y=MISSING, *_extra):
        interface_name = type(self).__name__
        for position, value in enumerate((glyphRuns, x, y)):
            if value is MISSING:
                raise missing_error(interface_name, 'fillGlyphRuns', 3, position,
                                    constructor=False)
        runs = self._glyph_run_sequence(glyphRuns, 'fillGlyphRuns')
        xs = strict_double(x, interface_name, 'fillGlyphRuns')
        ys = strict_double(y, interface_name, 'fillGlyphRuns')
        for run in runs:
            self._draw_glyph_run(run, xs, ys)

    def fn_strokeGlyphRuns(self, glyphRuns=MISSING, x=MISSING, y=MISSING, *_extra):
        interface_name = type(self).__name__
        for position, value in enumerate((glyphRuns, x, y)):
            if value is MISSING:
                raise missing_error(interface_name, 'strokeGlyphRuns', 3, position,
                                    constructor=False)
        runs = self._glyph_run_sequence(glyphRuns, 'strokeGlyphRuns')
        xs = strict_double(x, interface_name, 'strokeGlyphRuns')
        ys = strict_double(y, interface_name, 'strokeGlyphRuns')
        for run in runs:
            self._draw_glyph_run(run, xs, ys, self._stroke_state())

    def _draw_text_cluster(self, text_cluster, x, y, options, stroke=None):
        interface_name = type(self).__name__
        member = 'strokeTextCluster' if stroke is not None else 'fillTextCluster'
        cluster_x = options.get('x', text_cluster._x)
        cluster_y = options.get('y', text_cluster._y)
        align = options.get('align', text_cluster._align)
        baseline = options.get('baseline', text_cluster._baseline)
        shaped = text_cluster._shaped_text
        layout = shaped._layout if shaped is not None else None
        if layout is None:
            return
        self._draw_layout_range(
            layout, cluster_x + x, cluster_y + y,
            self._stroke if stroke is not None else self._fill, stroke,
            align, baseline, text_cluster._start, text_cluster._end)

    def fn_fillTextCluster(self, textCluster=MISSING, x=MISSING, y=MISSING,
                           options=MISSING, *_extra):
        interface_name = type(self).__name__
        for position, value in enumerate((textCluster, x, y)):
            if value is MISSING:
                raise missing_error(interface_name, 'fillTextCluster', 3, position,
                                    constructor=False)
        from ....foundation.arguments import interface_value
        cluster = interface_value(textCluster, 'TextCluster', interface_name,
                                  'fillTextCluster', 1)
        xs = strict_double(x, interface_name, 'fillTextCluster')
        ys = strict_double(y, interface_name, 'fillTextCluster')
        parsed = (parse_text_cluster_options(options, interface_name,
                                             'fillTextCluster')
                  if options is not MISSING else {})
        self._draw_text_cluster(cluster, xs, ys, parsed)

    def fn_strokeTextCluster(self, textCluster=MISSING, x=MISSING, y=MISSING,
                             options=MISSING, *_extra):
        interface_name = type(self).__name__
        for position, value in enumerate((textCluster, x, y)):
            if value is MISSING:
                raise missing_error(interface_name, 'strokeTextCluster', 3, position,
                                    constructor=False)
        from ....foundation.arguments import interface_value
        cluster = interface_value(textCluster, 'TextCluster', interface_name,
                                  'strokeTextCluster', 1)
        xs = strict_double(x, interface_name, 'strokeTextCluster')
        ys = strict_double(y, interface_name, 'strokeTextCluster')
        parsed = (parse_text_cluster_options(options, interface_name,
                                             'strokeTextCluster')
                  if options is not MISSING else {})
        self._draw_text_cluster(cluster, xs, ys, parsed, self._stroke_state())

    def fn_rect(self, x=MISSING, y=MISSING, width=MISSING, height=MISSING, *_extra):
        x, y, width, height = self._path_numbers('rect', (x, y, width, height))
        if not all(math.isfinite(value) for value in (x, y, width, height)):
            return
        self._path.move_to(self._device(x, y))
        for px, py in ((x+width,y), (x+width,y+height), (x,y+height)):
            self._path.line_to(self._device(px, py))
        self._path.close()

    def fn_beginPath(self, *_): self._path = _CanvasPath()
    def _path_numbers(self, method, values):
        for index, value in enumerate(values):
            if value is MISSING:
                raise missing_error(type(self).__name__, method, len(values), index,
                                    constructor=False)
        return tuple(float(number(value)) for value in values)

    def fn_moveTo(self, x=MISSING, y=MISSING, *_):
        x, y = self._path_numbers('moveTo', (x, y))
        if math.isfinite(x) and math.isfinite(y):
            self._path.move_to(self._device(x, y))
    def fn_lineTo(self, x=MISSING, y=MISSING, *_):
        x, y = self._path_numbers('lineTo', (x, y))
        if not math.isfinite(x) or not math.isfinite(y): return
        self._path.line_to(self._device(x, y))
    def fn_arc(self, x=MISSING, y=MISSING, r=MISSING, start=MISSING, end=MISSING,
               anticlockwise=False, *_):
        x, y, r, start, end = self._path_numbers('arc', (x, y, r, start, end))
        if not all(math.isfinite(value) for value in (x, y, r, start, end)):
            return
        if r < 0:
            raise IndexSizeError(
                f"Failed to execute 'arc' on '{type(self).__name__}':"
                f" The radius provided ({number_text(r)}) is negative.")
        # Blink records a lone arc on an empty path as a PaintOp arc, not as
        # the oval path built by ellipse().
        try:
            radius_float = struct.unpack('f', struct.pack('f', r))[0]
        except OverflowError:
            radius_float = math.inf
        special_arc = not self._path.contours and radius_float >= 1.0
        self._add_ellipse(x, y, r, r, 0, start, end, anticlockwise, special_arc)
    def fn_closePath(self, *_):
        """Close the last subpath; nothing at all when the path is empty."""
        self._path.close()
    def fn_bezierCurveTo(self, cp1x=MISSING, cp1y=MISSING, cp2x=MISSING,
                         cp2y=MISSING, x=MISSING, y=MISSING, *_):
        self._curve_to('bezierCurveTo', (cp1x, cp1y, cp2x, cp2y, x, y))
    def fn_quadraticCurveTo(self, cpx=MISSING, cpy=MISSING, x=MISSING, y=MISSING, *_):
        self._curve_to('quadraticCurveTo', (cpx, cpy, x, y))
    def _curve_to(self, method, values):
        values = self._path_numbers(method, values)
        if all(math.isfinite(value) for value in values):
            self._path.curve_to(*(self._device(*values[i:i+2]) for i in range(0, len(values), 2)))
    def fn_ellipse(self, x=MISSING, y=MISSING, rx=MISSING, ry=MISSING,
                   rotation=MISSING, start=MISSING, end=MISSING,
                   anticlockwise=False, *_):
        """An ellipse arc; non-finite values are ignored, a negative radius is refused."""
        values = self._path_numbers('ellipse', (x, y, rx, ry, rotation, start, end))
        if not all(math.isfinite(value) for value in values): return
        x, y, rx, ry, rotation, start, end = values
        anticlockwise = boolean(anticlockwise)
        for radius, axis in ((rx, "major"), (ry, "minor")):
            if radius < 0:
                raise IndexSizeError(
                    f"Failed to execute 'ellipse' on '{type(self).__name__}':"
                    f" The {axis}-axis radius provided ({number_text(radius)}) is negative.")
        self._add_ellipse(x, y, rx, ry, rotation, start, end, anticlockwise, False)
    def _add_ellipse(self, x, y, rx, ry, rotation, start, end, anticlockwise, special_arc):
        sweep = end - start
        if abs(sweep) >= math.tau:
            sweep = -math.tau if anticlockwise else math.tau
        elif anticlockwise and sweep > 0:
            sweep -= math.tau
        elif not anticlockwise and sweep < 0:
            sweep += math.tau
        center = self._device(x, y)
        a, b, c, d, _e, _f = self._transform
        if a*d - b*c == 0:
            return
        cosine, sine = math.cos(rotation), math.sin(rotation)
        u = (rx*(a*cosine + c*sine), rx*(b*cosine + d*sine))
        v = (ry*(-a*sine + c*cosine), ry*(-b*sine + d*cosine))
        if special_arc:
            arc_op = (x, y, ry, start, end, bool(anticlockwise), tuple(self._transform))
            self._path.ellipse(center, u, v, start % math.tau, sweep, None, arc_op)
        else:
            blink = (x, y, rx, ry, rotation, start, end, anticlockwise) + tuple(self._transform)
            self._path.ellipse(center, u, v, start % math.tau, sweep, blink)
    def fn_isPointInPath(self, x=MISSING, y=MISSING, fillRule="nonzero", *_extra):
        """Test the current path in canvas coordinates, including implicit closes."""
        interface = type(self).__name__
        x, y = self._path_numbers('isPointInPath', (x, y))
        rule = "nonzero" if fillRule is pyv8.Undefined else str(dom_string(fillRule))
        if rule not in ("nonzero", "evenodd"):
            raise enum_error(interface, 'isPointInPath', rule, "CanvasFillRule")
        if not math.isfinite(x) or not math.isfinite(y):
            return False
        return self._path.contains(x, y, rule)
    def get_shadowColor(self): return self._shadow
    def set_shadowColor(self, value):
        """A colour the parser refuses is ignored, leaving the state as it was."""
        color = parse_color(value)
        if color is not None:
            self._shadow = serialize_color(color)
            self._shadow_rgba = canvas_color(self._shadow)
    def fn_fill(self, *args):
        """Fill the current path; a path argument draws nothing here, as a stub one would."""
        interface = type(self).__name__
        rule = "nonzero"
        if args:
            first = args[0]
            if isinstance(first, str):
                rule = first
            elif isinstance(first, (int, float)) and not isinstance(first, bool):
                raise signature_error(interface, 'fill')
            elif len(args) > 1 and isinstance(args[1], str):
                rule = args[1]
        if rule not in ("nonzero", "evenodd"):
            raise enum_error(interface, 'fill', rule, "CanvasFillRule")
        if self._surface is not None:
            rgba, gradient = self._brush(self._fill)
            self._surface.draw_verbs(self._path.fill_verbs(), rgba, gradient, self._composite,
                                     None, rule == "evenodd",
                                     self._shadow_state(), self._global_alpha, self._transform)

    def fn_stroke(self, *_):
        if self._surface is not None:
            rgba, gradient = self._brush(self._stroke)
            self._surface.draw_verbs(self._path.stroke_verbs(), rgba, gradient,
                                     self._composite, self._stroke_state(), False,
                                     self._shadow_state(), self._global_alpha, self._transform)

    def fn_strokeRect(self, x=0, y=0, w=0, h=0, *_):
        self._draw_rectangle(x, y, w, h, self._stroke, self._composite, self._stroke_state())

    def fn_scale(self, x=MISSING, y=MISSING, *_extra):
        """Multiply the transform; a non-finite factor is ignored, as Chromium ignores it."""
        interface = type(self).__name__
        for position, value in enumerate((x, y)):
            if value is MISSING:
                raise missing_error(interface, 'scale', 2, position, constructor=False)
        sx, sy = float(x), float(y)
        if not (math.isfinite(sx) and math.isfinite(sy)): return
        a, b, c, d, e, f = self._transform
        transform = (a * sx, b * sx, c * sy, d * sy, e, f)
        if transform != self._transform:
            self._path.materialize_arc_op()
            self._transform = transform
    def fn_translate(self, x=MISSING, y=MISSING, *_extra):
        for index, value in enumerate((x, y)):
            if value is MISSING:
                raise missing_error('CanvasRenderingContext2D', 'translate', 2, index,
                                    constructor=False)
        self.fn_transform(1, 0, 0, 1, x, y)
    def fn_rotate(self, angle=MISSING, *_extra):
        if angle is MISSING:
            raise missing_error('CanvasRenderingContext2D', 'rotate', 1, 0,
                                constructor=False)
        angle = float(number(angle))
        if not math.isfinite(angle): return
        cosine, sine = math.cos(angle), math.sin(angle)
        transform = _multiply_2d(self._transform,
                                 (cosine, sine, -sine, cosine, 0, 0))
        if transform != self._transform:
            self._path.materialize_arc_op()
            self._transform = transform
    def fn_transform(self, a=MISSING, b=MISSING, c=MISSING, d=MISSING,
                     e=MISSING, f=MISSING, *_extra):
        values = (a, b, c, d, e, f)
        for index, value in enumerate(values):
            if value is MISSING:
                raise missing_error('CanvasRenderingContext2D', 'transform', 6, index,
                                    constructor=False)
        values = tuple(float(number(value)) for value in values)
        if all(math.isfinite(value) for value in values):
            transform = _multiply_2d(self._transform, values)
            if transform != self._transform:
                self._path.materialize_arc_op()
                self._transform = transform
    def fn_setTransform(self, *args):
        if not args:
            if self._transform != _IDENTITY:
                self._path.materialize_arc_op()
                self._transform = _IDENTITY
            return
        if len(args) == 1:
            from ...dom.matrix import init_matrix_values
            matrix, _ = init_matrix_values(args[0])
            values = (matrix[0], matrix[1], matrix[4], matrix[5], matrix[12], matrix[13])
        else:
            if len(args) < 6:
                raise signature_error('CanvasRenderingContext2D', 'setTransform')
            values = tuple(float(number(value)) for value in args[:6])
        if all(math.isfinite(value) for value in values) and values != self._transform:
            self._path.materialize_arc_op()
            self._transform = values
    def fn_resetTransform(self, *_extra):
        if self._transform != _IDENTITY:
            self._path.materialize_arc_op()
            self._transform = _IDENTITY
    def fn_getTransform(self, *_extra):
        from ...dom.matrix import DOMMatrix
        return DOMMatrix(list(self._transform))
    def fn_createRadialGradient(self, x0=MISSING, y0=MISSING, r0=MISSING,
                              x1=MISSING, y1=MISSING, r1=MISSING, *_extra):
        return self._gradient('radial', (x0, y0, r0, x1, y1, r1))

    def fn_drawImage(self, *args):
        """Draw a source onto this surface, with Blink's overloads and its silences."""
        from ...page_errors import InvalidStateError
        interface = type(self).__name__
        if not args:
            raise missing_error(interface, 'drawImage', 3, 0, constructor=False)
        source, rest = args[0], args[1:]
        if len(rest) == 2:
            sx, sy, sw, sh = 0.0, 0.0, MISSING, MISSING
            dx, dy, dw, dh = float(rest[0]), float(rest[1]), MISSING, MISSING
        elif len(rest) == 4:
            dx, dy, dw, dh = (float(value) for value in rest)
            sx, sy, sw, sh = 0.0, 0.0, MISSING, MISSING
        elif len(rest) == 8:
            sx, sy, sw, sh, dx, dy, dw, dh = (float(value) for value in rest)
        else:
            raise signature_error(interface, 'drawImage')
        if not _is_canvas_image_source(source):
            raise IdlArgumentError(
                f"Failed to execute 'drawImage' on '{interface}':"
                f" The provided value is not of type '({_CANVAS_IMAGE_SOURCE})'.")
        numbers = [sx, sy, dx, dy] + [value for value in (sw, sh, dw, dh) if value is not MISSING]
        if not all(math.isfinite(value) for value in numbers): return
        if int(getattr(source, '_width', 1)) <= 0 or int(getattr(source, '_height', 1)) <= 0:
            raise InvalidStateError(
                f"Failed to execute 'drawImage' on '{interface}':"
                " The image argument is a canvas element with a width or height of 0.")
        if (type(source).__name__ == 'HTMLImageElement'
                and getattr(source, '_image_complete', False)
                and source._natural_size() == (0, 0)):
            raise InvalidStateError(
                f"Failed to execute 'drawImage' on '{interface}':"
                " The HTMLImageElement provided is in the 'broken' state.")
        if self._surface is None:
            return
        image = bitmap_source_image(source)
        if image is None:
            return
        if sw is MISSING:
            sw, sh = image.size
        if dw is MISSING:
            dw, dh = sw, sh
        if sw < 0: sx, sw = sx + sw, -sw
        if sh < 0: sy, sh = sy + sh, -sh
        if dw < 0: dx, dw = dx + dw, -dw
        if dh < 0: dy, dh = dy + dh, -dh
        if not (sw and sh and dw and dh):
            return
        will_read_frequently = bool(self._creation.get("willReadFrequently", False))
        legacy_cpu = will_read_frequently and cpu_backed_image_source(source)
        gpu_surface = not will_read_frequently and not isinstance(self._surface, Float16Surface)
        self._surface.draw_image(image, (sx, sy, sx + sw, sy + sh),
                                 (dx, dy, dx + dw, dy + dh), self._transform, self._composite,
                                 self._image_smoothing, self._shadow_state(),
                                 self._global_alpha, legacy_cpu, gpu_surface)

    def fn_getContextAttributes(self, *_):
        """The settings ``getContext`` was given, under the dictionary's own defaults."""
        return {
            "alpha": bool(self._creation.get("alpha", True)),
            "desynchronized": bool(self._creation.get("desynchronized", False)),
            "colorSpace": self._color_space(),
            "colorType": self._color_type(),
            "toneMapping": {"mode": "standard"},
            "willReadFrequently": bool(self._creation.get("willReadFrequently", False)),
        }
    def get_globalAlpha(self): return self._global_alpha
    def set_globalAlpha(self, value):
        value = float(number(value))
        if math.isfinite(value) and 0.0 <= value <= 1.0:
            self._global_alpha = value
    def get_imageSmoothingEnabled(self): return self._image_smoothing
    def set_imageSmoothingEnabled(self, value):
        self._image_smoothing = bool(boolean(value))
    def get_lineWidth(self): return self._line_width
    def set_lineWidth(self, value):
        value = float(number(value))
        if math.isfinite(value) and value > 0.0:
            self._line_width = value
    def get_miterLimit(self): return self._miter_limit
    def set_miterLimit(self, value):
        value = float(number(value))
        if math.isfinite(value) and value > 0.0:
            self._miter_limit = value
    def get_lineDashOffset(self): return self._line_dash_offset
    def set_lineDashOffset(self, value):
        value = float(number(value))
        if math.isfinite(value):
            self._line_dash_offset = value
    def get_shadowBlur(self): return self._shadow_blur
    def set_shadowBlur(self, value):
        value = float(number(value))
        if math.isfinite(value) and value >= 0.0:
            self._shadow_blur = value
    def get_shadowOffsetX(self): return self._shadow_offset_x
    def set_shadowOffsetX(self, value):
        value = float(number(value))
        if math.isfinite(value):
            self._shadow_offset_x = value
    def get_shadowOffsetY(self): return self._shadow_offset_y
    def set_shadowOffsetY(self, value):
        value = float(number(value))
        if math.isfinite(value):
            self._shadow_offset_y = value
    def get_globalCompositeOperation(self): return self._composite
    def set_globalCompositeOperation(self, value):
        """A name outside the two lists is ignored, leaving the state as it was."""
        text = str(dom_string(value))
        if text in _COMPOSITE_OPERATIONS or text in _BLEND_OPERATIONS:
            self._composite = text
    def get_filter(self): return self._filter
    def set_filter(self, value):
        """A value CSS would not parse is ignored; an object is kept as Chromium keeps it."""
        if is_nullish(value): return
        if not isinstance(value, str):
            self._filter = value
        elif _parses_as_filter(str(value)):
            self._filter = str(value)
    def fn_measureText(self, text=MISSING, *_):
        """The shaped metrics for *text* under the current canvas text styles."""
        interface_name = type(self).__name__
        if text is MISSING:
            raise missing_error(interface_name, 'measureText', 1, 0, constructor=False)
        layout = self._current_text_layout(str(dom_string(text)))
        return TextMetrics(**layout.glyph_metrics(),
                           shaped_text=ShapedText(layout),
                           baseline_y=layout.baseline_y)
    def fn_save(self, *_):
        self._stack.append((self._fill, self._stroke, self._font, self._baseline,
                            self._composite, self._filter, self._transform, self._shadow,
                            self._line_cap, self._line_join, self._direction,
                            self._smoothing_quality, list(self._line_dash),
                            self._line_width, self._miter_limit, self._line_dash_offset,
                            self._image_smoothing, self._global_alpha, self._shadow_rgba,
                            self._shadow_blur, self._shadow_offset_x, self._shadow_offset_y))
    def fn_restore(self, *_):
        if self._stack:
            saved = self._stack.pop()
            if saved[6] != self._transform:
                self._path.materialize_arc_op()
            (self._fill, self._stroke, self._font, self._baseline,
             self._composite, self._filter, self._transform, self._shadow,
             self._line_cap, self._line_join, self._direction,
             self._smoothing_quality, self._line_dash,
             self._line_width, self._miter_limit, self._line_dash_offset,
             self._image_smoothing, self._global_alpha, self._shadow_rgba,
             self._shadow_blur, self._shadow_offset_x, self._shadow_offset_y) = saved

    def _gradient(self, kind, values):
        interface = type(self).__name__
        member = 'createLinearGradient' if kind == 'linear' else 'createRadialGradient'
        for index, value in enumerate(values):
            if value is MISSING:
                raise missing_error(interface, member, len(values), index, constructor=False)
        values = tuple(float(number(value)) for value in values)
        if not all(math.isfinite(value) for value in values):
            raise PageTypeError(f"Failed to execute '{member}' on '{interface}': "
                                "The provided double value is non-finite.")
        if kind == 'radial':
            for index in (2, 5):
                if values[index] < 0:
                    radius = 'r0' if index == 2 else 'r1'
                    raise IndexSizeError(f"Failed to execute '{member}' on '{interface}': "
                                         f"The {radius} provided is less than 0.")
        return CanvasGradient(values)

    def fn_createLinearGradient(self, x0=MISSING, y0=MISSING, x1=MISSING, y1=MISSING, *_extra):
        return self._gradient('linear', (x0, y0, x1, y1))
