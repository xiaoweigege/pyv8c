"""Half-float canvas pixels, kept apart from the 8-bit Skia raster."""

from array import array
import math
import struct

from pyv8c._native import RasterCanvas, RasterImage


def _half(value):
    """Round to the nearest binary16, the precision a float16 canvas stores."""
    try:
        return struct.unpack('<e', struct.pack('<e', float(value)))[0]
    except OverflowError:
        return math.copysign(math.inf, value)


def _clamp(value):
    return 0.0 if value < 0.0 else 1.0 if value > 1.0 else value


class Float16Surface:
    """RGBA straight-alpha float16 pixels in the canvas's own colour space."""

    def __init__(self, width, height):
        self._width = max(0, int(width))
        self._height = max(0, int(height))
        self._pixels = array('f', [0.0]) * (self._width * self._height * 4)

    @property
    def size(self):
        return (self._width, self._height)

    def _store(self, x, y, red, green, blue, alpha):
        index = (y * self._width + x) * 4
        self._pixels[index] = _half(red)
        self._pixels[index + 1] = _half(green)
        self._pixels[index + 2] = _half(blue)
        self._pixels[index + 3] = _half(alpha)

    def read(self, x, y, width, height):
        """RGBA floats of a half-open rectangle; pixels outside the canvas are zero."""
        out = [0.0] * (width * height * 4)
        for row in range(height):
            source_y = y + row
            if source_y < 0 or source_y >= self._height:
                continue
            for column in range(width):
                source_x = x + column
                if source_x < 0 or source_x >= self._width:
                    continue
                source = (source_y * self._width + source_x) * 4
                dest = (row * width + column) * 4
                out[dest:dest + 4] = self._pixels[source:source + 4]
        return out

    def write(self, offset, size, pixels, crop):
        """Write a ``size`` buffer's dirty rectangle (bytes 0..255 or floats 0..1)."""
        width, height = size
        left, top, right, bottom = crop
        dest_x, dest_y = offset
        floats = not isinstance(pixels, (bytes, bytearray, memoryview))
        for row in range(top, bottom):
            target_y = dest_y + row - top
            if target_y < 0 or target_y >= self._height:
                continue
            for column in range(left, right):
                target_x = dest_x + column - left
                if target_x < 0 or target_x >= self._width:
                    continue
                source = (row * width + column) * 4
                if floats:
                    values = pixels[source:source + 4]
                    red, green, blue, alpha = (float(value) for value in values)
                else:
                    red, green, blue, alpha = (pixels[source + i] / 255.0 for i in range(4))
                self._store(target_x, target_y, red, green, blue, alpha)

    def draw_solid_rect(self, bounds, transform, rgba, blend, alpha):
        """Fill an axis-aligned rectangle with float components in canvas space."""
        red, green, blue, source_alpha = rgba
        source_alpha = _clamp(source_alpha * alpha)
        a, b, c, d, e, f = transform
        left, top, right, bottom = bounds
        if b == 0 and c == 0:
            corners = [(a * left + e, d * top + f), (a * right + e, d * bottom + f)]
            x0, y0 = corners[0]
            x1, y1 = corners[1]
        else:
            points = [(a * x + c * y + e, b * x + d * y + f)
                      for x in (left, right) for y in (top, bottom)]
            x0, x1 = min(point[0] for point in points), max(point[0] for point in points)
            y0, y1 = min(point[1] for point in points), max(point[1] for point in points)
        x0, x1 = sorted((x0, x1))
        y0, y1 = sorted((y0, y1))
        start_x, end_x = max(0, math.ceil(x0 - 0.5)), min(self._width, math.ceil(x1 - 0.5))
        start_y, end_y = max(0, math.ceil(y0 - 0.5)), min(self._height, math.ceil(y1 - 0.5))
        if blend == "clear":
            for py in range(start_y, end_y):
                for px in range(start_x, end_x):
                    self._store(px, py, 0.0, 0.0, 0.0, 0.0)
            return
        for py in range(start_y, end_y):
            for px in range(start_x, end_x):
                if blend == "copy" or source_alpha >= 1.0:
                    self._store(px, py, red, green, blue, source_alpha)
                    continue
                index = (py * self._width + px) * 4
                dr, dg, db, da = (self._pixels[index + i] for i in range(4))
                inverse = 1.0 - source_alpha
                out_alpha = source_alpha + da * inverse
                if out_alpha <= 0.0:
                    self._store(px, py, 0.0, 0.0, 0.0, 0.0)
                    continue
                self._store(px, py,
                            (red * source_alpha + dr * da * inverse) / out_alpha,
                            (green * source_alpha + dg * da * inverse) / out_alpha,
                            (blue * source_alpha + db * da * inverse) / out_alpha,
                            out_alpha)

    def _as_bytes(self):
        out = bytearray(len(self._pixels))
        for index, value in enumerate(self._pixels):
            out[index] = int(math.floor(_clamp(value) * 255 + 0.5))
        return bytes(out)

    def _raster(self):
        raster = RasterCanvas(self._width, self._height)
        if self._pixels:
            raster.write((0, 0), (self._width, self._height), self._as_bytes(),
                         (0, 0, self._width, self._height))
        return raster

    def _adopt(self, raster):
        pixels = raster.read(0, 0, self._width, self._height)
        for index, value in enumerate(pixels):
            self._pixels[index] = _half(value / 255.0)

    def draw_rect(self, bounds, transform, rgba, gradient, blend, stroke, shadow, alpha):
        if gradient is None and stroke is None and shadow is None:
            components = tuple(value / 255.0 for value in rgba[:3]) + (rgba[3] / 255.0,)
            self.draw_solid_rect(bounds, transform, components, blend, alpha)
            return
        raster = self._raster()
        raster.draw_rect(bounds, transform, rgba, gradient, blend, stroke, shadow, alpha)
        self._adopt(raster)

    def _forward(self, method, *args):
        raster = self._raster()
        getattr(raster, method)(*args)
        self._adopt(raster)

    def draw_text(self, *args):
        self._forward("draw_text", *args)

    def draw_path(self, *args):
        self._forward("draw_path", *args)

    def draw_verbs(self, *args):
        self._forward("draw_verbs", *args)

    def draw_image(self, *args):
        self._forward("draw_image", *args)

    def snapshot(self):
        return RasterImage.from_rgba(self._width, self._height, self._as_bytes())
