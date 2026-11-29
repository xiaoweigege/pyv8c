"""RGBA pixel buffer used when Pillow is not installed.

Axis-aligned rectangles land here, and composited text is blended on top.
Gradients, curves, and path fills stay unrasterized.
"""

import struct
import zlib


def _paeth(left, above, upper_left):
    """PNG Paeth predictor."""
    estimate = left + above - upper_left
    left_distance = abs(estimate - left)
    above_distance = abs(estimate - above)
    diagonal = abs(estimate - upper_left)
    if left_distance <= above_distance and left_distance <= diagonal:
        return left
    if above_distance <= diagonal:
        return above
    return upper_left


class PixelSurface:
    """A straight-alpha RGBA buffer with the Pillow methods canvas code already calls."""

    def __init__(self, width, height, pixels=None):
        self._width = max(0, int(width))
        self._height = max(0, int(height))
        count = self._width * self._height * 4
        if pixels is None:
            self._pixels = bytearray(count)
        else:
            data = pixels if isinstance(pixels, bytearray) else bytearray(pixels)
            if len(data) < count:
                data.extend(bytes(count - len(data)))
            self._pixels = data[:count]

    @property
    def size(self):
        return (self._width, self._height)

    def convert(self, mode):
        if mode != "RGBA":
            raise ValueError(mode)
        return self

    def tobytes(self):
        return bytes(self._pixels)

    def crop(self, box):
        """A half-open box. Samples outside this surface are transparent black."""
        left, top, right, bottom = (int(round(value)) for value in box)
        width, height = max(0, right - left), max(0, bottom - top)
        out = bytearray(width * height * 4)
        for row in range(height):
            source_y = top + row
            if source_y < 0 or source_y >= self._height:
                continue
            for column in range(width):
                source_x = left + column
                if source_x < 0 or source_x >= self._width:
                    continue
                source = (source_y * self._width + source_x) * 4
                dest = (row * width + column) * 4
                out[dest:dest + 4] = self._pixels[source:source + 4]
        return PixelSurface(width, height, out)

    def resize(self, size):
        """Nearest-neighbor resize. The same size returns this surface."""
        width, height = int(size[0]), int(size[1])
        if (width, height) == (self._width, self._height):
            return self
        out = bytearray(max(0, width) * max(0, height) * 4)
        if width <= 0 or height <= 0 or self._width <= 0 or self._height <= 0:
            return PixelSurface(max(0, width), max(0, height), out)
        for row in range(height):
            source_y = min(self._height - 1, row * self._height // height)
            for column in range(width):
                source_x = min(self._width - 1, column * self._width // width)
                source = (source_y * self._width + source_x) * 4
                dest = (row * width + column) * 4
                out[dest:dest + 4] = self._pixels[source:source + 4]
        return PixelSurface(width, height, out)

    def paste(self, source, box):
        """Replace destination pixels, the same operation Pillow's ``paste`` uses here."""
        if not isinstance(source, PixelSurface):
            raise TypeError("paste source must be a PixelSurface")
        self._blit(source, int(box[0]), int(box[1]))

    def _blit(self, source, x, y):
        width, height = source.size
        for row in range(height):
            dest_y = y + row
            if dest_y < 0 or dest_y >= self._height:
                continue
            for column in range(width):
                dest_x = x + column
                if dest_x < 0 or dest_x >= self._width:
                    continue
                source_at = (row * width + column) * 4
                dest_at = (dest_y * self._width + dest_x) * 4
                self._pixels[dest_at:dest_at + 4] = source._pixels[source_at:source_at + 4]

    def fill_rect(self, box, rgba):
        """Source-over into a half-open rectangle. An opaque source replaces the pixel."""
        red, green, blue, alpha = (int(channel) for channel in rgba)
        if alpha == 0:
            return
        left = max(0, int(box[0]))
        top = max(0, int(box[1]))
        right = min(self._width, int(box[2]))
        bottom = min(self._height, int(box[3]))
        if right <= left or bottom <= top:
            return
        if alpha == 255:
            pixel = bytes((red & 255, green & 255, blue & 255, 255))
            span = pixel * (right - left)
            for row in range(top, bottom):
                start = (row * self._width + left) * 4
                self._pixels[start:start + len(span)] = span
            return
        inverse = 255 - alpha
        for row in range(top, bottom):
            for column in range(left, right):
                dest = (row * self._width + column) * 4
                dest_red, dest_green, dest_blue, dest_alpha = self._pixels[dest:dest + 4]
                out_alpha = alpha + (dest_alpha * inverse + 127) // 255
                if out_alpha == 0:
                    self._pixels[dest:dest + 4] = b"\x00\x00\x00\x00"
                    continue
                self._pixels[dest] = (red * alpha + dest_red * dest_alpha * inverse // 255) // out_alpha
                self._pixels[dest + 1] = (green * alpha + dest_green * dest_alpha * inverse // 255) // out_alpha
                self._pixels[dest + 2] = (blue * alpha + dest_blue * dest_alpha * inverse // 255) // out_alpha
                self._pixels[dest + 3] = min(255, out_alpha)

    def clear_rect(self, box):
        """Write transparent black. ``clearRect`` replaces; it does not blend."""
        left = max(0, int(box[0]))
        top = max(0, int(box[1]))
        right = min(self._width, int(box[2]))
        bottom = min(self._height, int(box[3]))
        if right <= left or bottom <= top:
            return
        span = bytes(4 * (right - left))
        for row in range(top, bottom):
            start = (row * self._width + left) * 4
            self._pixels[start:start + len(span)] = span

    def source_over(self, pixels):
        """Blend a straight-RGBA buffer of this surface's size over the current pixels."""
        incoming = pixels if isinstance(pixels, memoryview) else memoryview(bytes(pixels))
        if len(incoming) != len(self._pixels):
            raise ValueError("pixel buffer size does not match the surface")
        for offset in range(0, len(incoming), 4):
            red = incoming[offset]
            green = incoming[offset + 1]
            blue = incoming[offset + 2]
            alpha = incoming[offset + 3]
            if alpha == 0:
                continue
            if alpha == 255:
                self._pixels[offset:offset + 4] = bytes((red, green, blue, 255))
                continue
            dest_red, dest_green, dest_blue, dest_alpha = self._pixels[offset:offset + 4]
            inverse = 255 - alpha
            out_alpha = alpha + (dest_alpha * inverse + 127) // 255
            if out_alpha == 0:
                self._pixels[offset:offset + 4] = b"\x00\x00\x00\x00"
                continue
            self._pixels[offset] = (red * alpha + dest_red * dest_alpha * inverse // 255) // out_alpha
            self._pixels[offset + 1] = (green * alpha + dest_green * dest_alpha * inverse // 255) // out_alpha
            self._pixels[offset + 2] = (blue * alpha + dest_blue * dest_alpha * inverse // 255) // out_alpha
            self._pixels[offset + 3] = min(255, out_alpha)


def decode_png(data):
    """Decode a non-interlaced 8-bit RGB or RGBA PNG, or ``None`` when it is not one.

    The bytes our canvas encoder writes are one zlib stream split across two IDAT
    chunks, filtered with PNG's Up filter. All five filters are undone.
    """
    try:
        return _decode_png(data)
    except (zlib.error, struct.error, ValueError, IndexError):
        return None


def _decode_png(data):
    if not isinstance(data, (bytes, bytearray)) or bytes(data[:8]) != b"\x89PNG\r\n\x1a\n":
        return None
    offset = 8
    width = height = color = None
    payload = bytearray()
    while offset + 12 <= len(data):
        length = struct.unpack_from(">I", data, offset)[0]
        kind = bytes(data[offset + 4:offset + 8])
        start = offset + 8
        end = start + length
        if end + 4 > len(data):
            raise ValueError("truncated PNG chunk")
        chunk = data[start:end]
        if kind == b"IHDR":
            width, height, depth, color, compression, filtering, interlace = struct.unpack(
                ">IIBBBBB", chunk)
            if (depth != 8 or interlace != 0 or color not in (2, 6)
                    or compression != 0 or filtering != 0):
                return None
        elif kind == b"IDAT":
            payload.extend(chunk)
        elif kind == b"IEND":
            break
        offset = end + 4
    if width is None or height is None or not payload:
        return None
    channels = 4 if color == 6 else 3
    stride = width * channels
    raw = zlib.decompress(bytes(payload))
    if len(raw) < height * (stride + 1):
        raise ValueError("PNG image data is short")
    pixels = bytearray(width * height * 4)
    previous = bytearray(stride)
    source = 0
    for row in range(height):
        kind = raw[source]
        source += 1
        scan = bytearray(raw[source:source + stride])
        source += stride
        _unfilter(kind, scan, previous, channels)
        previous = scan
        dest = row * width * 4
        if channels == 4:
            pixels[dest:dest + stride] = scan
        else:
            for column in range(width):
                sample = column * 3
                pixel = dest + column * 4
                pixels[pixel:pixel + 3] = scan[sample:sample + 3]
                pixels[pixel + 3] = 255
    return PixelSurface(width, height, pixels)


def _unfilter(kind, scan, previous, channels):
    stride = len(scan)
    if kind == 0:
        return
    if kind == 1:
        for index in range(stride):
            left = scan[index - channels] if index >= channels else 0
            scan[index] = (scan[index] + left) & 255
        return
    if kind == 2:
        for index in range(stride):
            scan[index] = (scan[index] + previous[index]) & 255
        return
    if kind == 3:
        for index in range(stride):
            left = scan[index - channels] if index >= channels else 0
            scan[index] = (scan[index] + (left + previous[index]) // 2) & 255
        return
    if kind == 4:
        for index in range(stride):
            left = scan[index - channels] if index >= channels else 0
            above = previous[index]
            upper_left = previous[index - channels] if index >= channels else 0
            scan[index] = (scan[index] + _paeth(left, above, upper_left)) & 255
        return
    raise ValueError("unknown PNG filter")
