"""Rust audio, Canvas, and C++ DOM components."""
from ._native import audio as audio, dom as dom

try:
    from ._native import RasterCanvas, RasterImage
except ImportError:  # the extension predates the Skia surface
    RasterCanvas = None
    RasterImage = None

__all__ = ("RasterCanvas", "RasterImage", "audio", "dom")
