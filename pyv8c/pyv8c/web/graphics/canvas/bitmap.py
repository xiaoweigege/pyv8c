"""Canvas bitmap implementation."""

from pyv8c import pyv8
from pyv8c._native import RasterCanvas, RasterImage
from ....idl import interface
from ....foundation.arguments import (MISSING, IdlArgumentError, dictionary, dom_string, integer,
                                      missing_error)


def signature_error(interface, member):
    """What the bindings raise when no overload accepts the arguments they were given."""
    return IdlArgumentError(
        f"Failed to execute '{member}' on '{interface}':"
        " No function was found that matched the signature provided.")


_PIXEL_FORMATS = ("rgba-unorm8", "rgba-float16")


def _image_data_settings(settings, color_space=None, pixel_format=None):
    """Resolve ImageDataSettings, or Chrome's enum refusal for a bad value."""
    options = {} if settings is None else dictionary(settings)
    chosen_space = color_space
    chosen_format = pixel_format
    if chosen_space is None:
        chosen_space = options.get("colorSpace", "srgb")
    if chosen_format is None:
        chosen_format = options.get("pixelFormat", "rgba-unorm8")
    chosen_space = str(dom_string(chosen_space))
    chosen_format = str(dom_string(chosen_format))
    if chosen_space not in ("srgb", "display-p3"):
        from .contexts import enum_error
        raise enum_error('ImageData', 'ImageData', chosen_space, "PredefinedColorSpace")
    if chosen_format not in _PIXEL_FORMATS:
        from .contexts import enum_error
        raise enum_error('ImageData', 'ImageData', chosen_format, "ImageDataPixelFormat")
    return chosen_space, chosen_format


def _typed_array_kind(value):
    try:
        return str(value._get("constructor")._get("name"))
    except Exception:
        return ""


def _build_data(values, pixel_format):
    kind = (pyv8.ArrayType.Float16Array if pixel_format == "rgba-float16"
            else pyv8.ArrayType.Uint8ClampedArray)
    prepared = [float(value) for value in values] if pixel_format == "rgba-float16" else list(values)
    return pyv8.JSTypeArray(prepared, kind)


@interface('ImageData', None)
class ImageData:
    """A rectangle of RGBA pixels, as ``getImageData`` hands it back."""

    def __init__(self, pixels=b"", width=0, height=0, settings=None, *,
                 color_space=None, pixel_format=None, **_):
        if isinstance(pixels, int) and not isinstance(pixels, bool):
            # new ImageData(sw, sh, settings?)
            sw, sh = int(pixels), int(width)
            if isinstance(height, (dict, pyv8.JSObject)):
                settings = height
            if sw <= 0 or sh <= 0:
                from ...page_errors import IndexSizeError
                raise IndexSizeError(
                    "Failed to construct 'ImageData': The source width or height is 0.")
            chosen_space, chosen_format = _image_data_settings(
                settings, color_space, pixel_format)
            size = sw * sh * 4
            zeros = [0.0] * size if chosen_format == "rgba-float16" else [0] * size
            self._width, self._height = sw, sh
            self._color_space, self._pixel_format = chosen_space, chosen_format
            self._data = _build_data(zeros, chosen_format)
            return
        chosen_space, chosen_format = _image_data_settings(
            settings, color_space, pixel_format)
        if isinstance(pixels, pyv8.JSTypeArray):
            kind = _typed_array_kind(pixels)
            if color_space is None and pixel_format is None and kind in ("Float16Array", "Uint8ClampedArray"):
                chosen_format = "rgba-float16" if kind == "Float16Array" else "rgba-unorm8"
            self._data = pixels
        else:
            self._data = _build_data(pixels, chosen_format)
        self._width, self._height = int(width), int(height)
        self._color_space, self._pixel_format = chosen_space, chosen_format

    def get_width(self): return self._width
    def get_height(self): return self._height
    def get_data(self): return self._data
    def get_colorSpace(self): return self._color_space
    def get_pixelFormat(self): return self._pixel_format


@interface('ImageBitmap', None)
class ImageBitmap:
    """A decoded image: ``drawImage`` draws it, and ``close`` empties it."""

    def __init__(self, image=None, width=0, height=0, *, cpu_backed=True, **_):
        self._image = image
        self._width, self._height = int(width), int(height)
        #: Whether Chrome keeps the bitmap in CPU raster memory (see
        #: ``cpu_backed_image_source``); drawing it onto a CPU-raster target
        #: then takes SkBitmapProcState's 4-bit bilinear path.
        self._cpu_backed = bool(cpu_backed)

    def get_width(self): return self._width
    def get_height(self): return self._height
    def fn_close(self, *_):
        """Emptied, as Chromium empties it: every later read reports 0."""
        self._image = None
        self._width = self._height = 0


_IMAGE_BITMAP_SOURCE = ("HTMLImageElement or SVGImageElement or HTMLVideoElement"
                        " or HTMLCanvasElement or Blob or ImageData or ImageBitmap"
                        " or OffscreenCanvas or VideoFrame")


def _is_bitmap_source(value):
    """Whether ``createImageBitmap`` may take this value."""
    return type(value).__name__ in ("HTMLImageElement", "SVGImageElement", "HTMLVideoElement",
                                    "HTMLCanvasElement", "Blob", "ImageData", "ImageBitmap",
                                    "OffscreenCanvas", "VideoFrame")


def raster_size_supported(width, height):
    return 0 < width <= 65535 and 0 < height <= 65535 and width * height <= 32768 * 8192


def cpu_backed_image_source(source):
    """Whether Chrome keeps this canvas image source in CPU raster memory.

    A 2D canvas is CPU-backed only with ``willReadFrequently``; WebGL canvases
    and ImageBitmaps made from GPU-backed canvases live on the GPU, while
    decoded images and ImageData are CPU-side.
    """
    context = getattr(source, "_context2d", None)
    if context is not None:
        return bool(context._creation.get("willReadFrequently", False))
    if isinstance(source, ImageBitmap):
        return source._cpu_backed
    if type(source).__name__ in ("HTMLCanvasElement", "OffscreenCanvas"):
        return getattr(source, "_webgl", None) is None and getattr(source, "_webgl2", None) is None
    return True


def bitmap_source_image(source):
    """The pixels behind an image source, or ``None`` when the engine has none for it."""
    if isinstance(source, ImageBitmap):
        return source._image
    context = getattr(source, "_context2d", None)
    if context is not None:
        return context._surface.snapshot() if context._surface is not None else None
    renderer = getattr(source, "_bitmap", None)
    if renderer is not None and renderer._bitmap is not None:
        return renderer._bitmap._image
    if type(source).__name__ in ("HTMLCanvasElement", "OffscreenCanvas"):
        width, height = source._width, source._height
        if raster_size_supported(width, height):
            webgl = getattr(source, "_webgl", None) or getattr(source, "_webgl2", None)
            if webgl is not None:
                pixels = webgl._backend().surface_pixels(webgl)
                if pixels is not None:
                    return RasterImage.from_rgba(width, height, pixels)
            return RasterCanvas(width, height).snapshot()
    if isinstance(source, ImageData):
        if source._width and source._height:
            if source._pixel_format == "rgba-float16":
                pixels = bytes(int(max(0.0, min(1.0, float(source._data[index]))) * 255 + 0.5)
                               for index in range(4 * source._width * source._height))
            else:
                pixels = bytes(int(source._data[index]) for index in range(4 * source._width * source._height))
            return RasterImage.from_rgba(source._width, source._height, pixels)
    for name in ("_bytes", "_body", "_buffer", "_image_bytes"):
        data = getattr(source, name, None)
        if isinstance(data, (bytes, bytearray)) and data:
            decoded = RasterImage.decode(bytes(data))
            if decoded is not None:
                return decoded
            if _looks_like_svg(source, data):
                from .svg_image import svg_image
                return svg_image(bytes(data), dark=_prefers_dark(source))
    return None


def _looks_like_svg(source, data):
    kind = str(getattr(source, '_image_type', '') or '').split(';')[0].strip().lower()
    if kind == 'image/svg+xml':
        return True
    head = bytes(data[:512]).lstrip()
    return head[:5] == b'<?xml' or head[:5] == b'<svg ' or head[:4] == b'<svg'


def _prefers_dark(source):
    document = getattr(source, 'ownerDocument', None)
    services = getattr(document, '_services', None)
    from ....foundation.environment import environment_of
    environment = environment_of(services)
    return bool(getattr(getattr(environment, 'media', None), 'prefers_dark', False))


def _resize_size(options, size):
    """The size ``resizeWidth``/``resizeHeight`` ask for, keeping the aspect ratio."""
    width, height = size
    asked = [options.get("resizeWidth"), options.get("resizeHeight")]
    wanted = [int(value) if value is not None else 0 for value in asked]
    if wanted[0] <= 0 and wanted[1] <= 0: return size
    if wanted[0] <= 0: wanted[0] = max(1, round(width * wanted[1] / height))
    if wanted[1] <= 0: wanted[1] = max(1, round(height * wanted[0] / width))
    return (wanted[0], wanted[1])


def create_image_bitmap(interface, image, arguments, services):
    """Chromium's ``createImageBitmap``: a promise, or a throw before one is made."""
    from ...page_errors import InvalidStateError, PageRangeError
    if image is MISSING:
        raise missing_error(interface, 'createImageBitmap', 1, 0, constructor=False)
    if not _is_bitmap_source(image):
        raise IdlArgumentError(
            f"Failed to execute 'createImageBitmap' on '{interface}':"
            f" The provided value is not of type '({_IMAGE_BITMAP_SOURCE})'.")
    rest, options = list(arguments), {}
    if len(rest) in (1, 5):
        options = dictionary(rest.pop())
    if len(rest) == 4:
        sx, sy, sw, sh = (integer(value, signed=True) for value in rest)
        if sw < 0: sx, sw = sx + sw, -sw
        if sh < 0: sy, sh = sy + sh, -sh
        if sw == 0 or sh == 0:
            raise PageRangeError(
                f"Failed to execute 'createImageBitmap' on '{interface}':"
                f" The crop rect {'height' if sw else 'width'} is 0.")
    elif rest:
        raise signature_error(interface, 'createImageBitmap')
    else:
        sx = sy = 0
        sw = sh = None
    cpu_backed = cpu_backed_image_source(image)
    bitmap = bitmap_source_image(image)
    if bitmap is None:
        reason = "The image source is not usable."
        if type(image).__name__ == "HTMLImageElement":
            if getattr(image, "_image_complete", False) and image._natural_size() == (0, 0):
                reason = "The HTMLImageElement provided is in the 'broken' state."
            elif image._natural_size() != (0, 0):
                reason = "The ImageBitmap could not be allocated."
        raise InvalidStateError(
            f"Failed to execute 'createImageBitmap' on '{interface}': {reason}")
    if bitmap.size[0] <= 0 or bitmap.size[1] <= 0:
        raise InvalidStateError(
            f"Failed to execute 'createImageBitmap' on '{interface}':"
            f" The image source's {'width' if bitmap.size[0] <= 0 else 'height'} is 0.")
    if sw is not None: bitmap = bitmap.crop((sx, sy, sw, sh))
    size = _resize_size(options, bitmap.size)
    if size != bitmap.size: bitmap = bitmap.resize(size)
    result = ImageBitmap(bitmap, bitmap.size[0], bitmap.size[1], cpu_backed=cpu_backed)
    realm = getattr(services, "realm_services", None)
    if realm is None: return result
    promise, resolve, _reject = realm.make_promise()
    resolve(result)
    return promise
