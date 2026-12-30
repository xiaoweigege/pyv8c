"""``TextCluster`` and its ``TextClusterOptions`` dictionary."""

import math

from pyv8c import pyv8

from ....idl import interface
from ....foundation.arguments import (MISSING, IdlArgumentError, dom_string,
                                      is_nullish, number)

__all__ = ["TextCluster", "parse_text_cluster_options"]

_TEXT_ALIGNS = ("start", "end", "left", "right", "center")
_TEXT_BASELINES = ("top", "hanging", "middle", "alphabetic", "ideographic", "bottom")


@interface("TextCluster", None)
class TextCluster:
    """One shaped cluster as ``TextMetrics.getTextClusters`` reports it."""

    def __init__(self, shaped_text=None, x=0.0, y=0.0, start=0, end=0,
                 align="left", baseline="alphabetic", **_):
        self._shaped_text = shaped_text
        self._x = float(x)
        self._y = float(y)
        self._start = int(start)
        self._end = int(end)
        self._align = align
        self._baseline = baseline

    def get_x(self): return self._x
    def get_y(self): return self._y
    def get_start(self): return self._start
    def get_end(self): return self._end
    def get_align(self): return self._align
    def get_baseline(self): return self._baseline


def _read(raw, name):
    if isinstance(raw, dict):
        value = raw.get(name, MISSING)
        return MISSING if value is MISSING or value is pyv8.Undefined else value
    value = raw._get(name)
    return MISSING if value is pyv8.Undefined else value


def parse_text_cluster_options(value, interface_name, member):
    """Convert a ``TextClusterOptions`` dictionary to a plain mapping."""
    if value is MISSING or is_nullish(value):
        return {}
    if isinstance(value, dict):
        raw = value
    elif isinstance(value, pyv8.JSObject):
        raw = value
    else:
        raise IdlArgumentError(
            f"Failed to execute '{member}' on '{interface_name}':"
            " The provided value is not of type 'TextClusterOptions'.")
    prefix = (f"Failed to execute '{member}' on '{interface_name}':"
              " Failed to read the '{property}' property from 'TextClusterOptions': ")
    result = {}
    align = _read(raw, "align")
    if align is not MISSING:
        text = str(dom_string(align))
        if text not in _TEXT_ALIGNS:
            raise IdlArgumentError(
                prefix.format(property="align")
                + f"The provided value '{text}' is not a valid enum value"
                  " of type CanvasTextAlign.")
        result["align"] = text
    baseline = _read(raw, "baseline")
    if baseline is not MISSING:
        text = str(dom_string(baseline))
        if text not in _TEXT_BASELINES:
            raise IdlArgumentError(
                prefix.format(property="baseline")
                + f"The provided value '{text}' is not a valid enum value"
                  " of type CanvasTextBaseline.")
        result["baseline"] = text
    for name in ("x", "y"):
        item = _read(raw, name)
        if item is MISSING:
            continue
        try:
            converted = float(number(item))
        except (TypeError, ValueError) as exc:
            raise IdlArgumentError(
                prefix.format(property=name)
                + "The provided value is not a finite number.") from exc
        if not math.isfinite(converted):
            raise IdlArgumentError(
                prefix.format(property=name)
                + "The provided double value is non-finite.")
        result[name] = converted
    return result
