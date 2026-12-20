"""Minimal ``MediaStream`` objects for ``canvas.captureStream``.

A canvas stream is a live view of the canvas in Chrome; pages built around
capture mostly inspect its tracks and call ``requestFrame``.  The tracks here
carry that shape without opening a media pipeline.
"""
from __future__ import annotations

import base64
import os
import uuid

from pyv8c import pyv8
from ...idl import interface
from ...foundation.arguments import MISSING, dictionary, dom_string, missing_error, number
from .events import EventTarget


def _new_id():
    return str(uuid.uuid4())


def _new_device_id():
    """Chrome labels a canvas capture track with 64 random bytes in base64."""
    return base64.b64encode(os.urandom(64)).decode("ascii")


#: Legacy ``mandatory`` names and the standard constraint they fill, with how Chromium
#: rounds the value (widths and heights truncate; ratios and rates keep the double).
_MANDATORY_CONSTRAINTS = {
    "maxAspectRatio": ("aspectRatio", "max", float),
    "minAspectRatio": ("aspectRatio", "min", float),
    "maxFrameRate": ("frameRate", "max", float),
    "minFrameRate": ("frameRate", "min", float),
    "maxWidth": ("width", "max", int),
    "minWidth": ("width", "min", int),
    "maxHeight": ("height", "max", int),
    "minHeight": ("height", "min", int),
}


@interface('MediaStreamTrack', 'EventTarget')
class MediaStreamTrack(EventTarget):
    def __init__(self, kind='video', label='', *, services=None, **kwargs):
        super().__init__(services=services, **kwargs)
        self._kind = dom_string(kind)
        self._id = _new_id()
        self._label = dom_string(label)
        self._enabled = True
        self._muted = False
        self._ready_state = 'live'
        self._content_hint = ''
        self._constraints = {}

    def get_kind(self): return self._kind
    def get_id(self): return self._id
    def get_label(self): return self._label
    def get_enabled(self): return self._enabled
    def set_enabled(self, value): self._enabled = bool(value)
    def get_muted(self): return self._muted
    def get_readyState(self): return self._ready_state
    def get_contentHint(self): return self._content_hint
    def set_contentHint(self, value): self._content_hint = dom_string(value)
    def get_stats(self): return None
    def get_onmute(self): return self._get_handler('onmute')
    def set_onmute(self, value): self._set_handler('onmute', value)
    def get_onunmute(self): return self._get_handler('onunmute')
    def set_onunmute(self, value): self._set_handler('onunmute', value)
    def get_onended(self): return self._get_handler('onended')
    def set_onended(self, value): self._set_handler('onended', value)

    def fn_stop(self, *_):
        self._ready_state = 'ended'

    def fn_clone(self, *_):
        clone = type(self)(self._kind, self._label, services=self._services)
        clone._enabled = self._enabled
        return clone

    def fn_getCapabilities(self, *_):
        canvas = getattr(self, "_canvas", None)
        if canvas is None:
            return {}
        width = int(canvas.get_width())
        height = int(canvas.get_height())
        return {
            "aspectRatio": {"max": width, "min": 1 / height if height else 0},
            "deviceId": self._label,
            "facingMode": [],
            "frameRate": {"max": self._frame_rate, "min": 0},
            "height": {"max": height, "min": 1},
            "resizeMode": ["none", "crop-and-scale"],
            "width": {"max": width, "min": 1},
        }

    def fn_getConstraints(self, *_):
        return {name: dict(spec) for name, spec in self._constraints.items()}

    def fn_getSettings(self, *_):
        canvas = getattr(self, "_canvas", None)
        if canvas is None:
            return {}
        width = int(canvas.get_width())
        height = int(canvas.get_height())
        return {
            "aspectRatio": width / height if height else 0,
            "deviceId": self._label,
            "frameRate": self._frame_rate,
            "height": height,
            "resizeMode": "none",
            "width": width,
        }

    def _apply_mandatory(self, mandatory):
        for name, value in dictionary(mandatory).items():
            rule = _MANDATORY_CONSTRAINTS.get(name)
            if rule is None:
                continue
            target, bound, convert = rule
            self._constraints.setdefault(target, {})[bound] = convert(number(value))

    def _apply_constraints(self, constraints):
        settings = dictionary(constraints)
        mandatory = settings.get("mandatory")
        if mandatory is not None:
            self._apply_mandatory(mandatory)
        for name in ("aspectRatio", "frameRate", "width", "height"):
            value = settings.get(name)
            if value is None:
                continue
            convert = int if name in ("width", "height") else float
            if not isinstance(value, (dict, pyv8.JSObject)):
                self._constraints.setdefault(name, {})["exact"] = convert(number(value))
                continue
            for bound, bound_value in dictionary(value).items():
                if bound in ("min", "max", "exact"):
                    self._constraints.setdefault(name, {})[bound] = convert(number(bound_value))

    def fn_applyConstraints(self, constraints=MISSING, *_):
        if constraints is not MISSING:
            self._apply_constraints(constraints)
        realm = getattr(self._services, "realm_services", None)
        if realm is None:
            return pyv8.JSPromise(resolve=None)
        promise, resolve, _reject = realm.make_promise()
        resolve(None)
        return promise


@interface('CanvasCaptureMediaStreamTrack', 'MediaStreamTrack')
class CanvasCaptureMediaStreamTrack(MediaStreamTrack):
    def __init__(self, canvas=None, *, label='', frame_rate=0, services=None, **kwargs):
        super().__init__('video', label or _new_device_id(), services=services, **kwargs)
        self._canvas = canvas
        self._frame_rate = frame_rate

    def get_canvas(self): return self._canvas

    def fn_requestFrame(self, *_):
        return None


@interface('MediaStream', 'EventTarget')
class MediaStream(EventTarget):
    def __init__(self, tracks=None, *, services=None, **kwargs):
        super().__init__(services=services, **kwargs)
        self._id = _new_id()
        self._tracks = []
        if tracks is not None:
            for track in tracks:
                self._tracks.append(track)

    def get_id(self): return self._id
    def get_active(self): return any(track._ready_state == 'live' for track in self._tracks)
    def get_onaddtrack(self): return self._get_handler('onaddtrack')
    def set_onaddtrack(self, value): self._set_handler('onaddtrack', value)
    def get_onremovetrack(self): return self._get_handler('onremovetrack')
    def set_onremovetrack(self, value): self._set_handler('onremovetrack', value)
    def get_onactive(self): return self._get_handler('onactive')
    def set_onactive(self, value): self._set_handler('onactive', value)
    def get_oninactive(self): return self._get_handler('oninactive')
    def set_oninactive(self, value): self._set_handler('oninactive', value)

    def fn_addTrack(self, track=MISSING, *_):
        if track is MISSING:
            raise missing_error('MediaStream', 'addTrack', 1, 0)
        if track not in self._tracks:
            self._tracks.append(track)

    def fn_removeTrack(self, track=MISSING, *_):
        if track is MISSING:
            raise missing_error('MediaStream', 'removeTrack', 1, 0)
        if track in self._tracks:
            self._tracks.remove(track)

    def fn_getTracks(self, *_):
        return list(self._tracks)

    def fn_getAudioTracks(self, *_):
        return [track for track in self._tracks if track._kind == 'audio']

    def fn_getVideoTracks(self, *_):
        return [track for track in self._tracks if track._kind == 'video']

    def fn_getTrackById(self, track_id='', *_):
        wanted = dom_string(track_id)
        return next((track for track in self._tracks if track._id == wanted), None)

    def fn_clone(self, *_):
        copies = [track.fn_clone() for track in self._tracks]
        return MediaStream(copies, services=self._services)
