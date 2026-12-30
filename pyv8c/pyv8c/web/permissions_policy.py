"""``PermissionsPolicy``: the features a document or frame can control."""

from urllib.parse import urlsplit


from ..idl import interface
from ..foundation.arguments import MISSING, dom_string, missing_error
from ..foundation.urls import origin_string, serialize_origin


#: The schemes a document can have an origin of its own in; anything else is opaque.
_TUPLE_SCHEMES = ("http", "https", "ws", "wss", "ftp")


#: The features Chrome reports, in the order ``features()`` answers with them.
FEATURES = (
    'geolocation', 'ch-ua-full-version-list', 'cross-origin-isolated', 'screen-wake-lock',
    'on-device-speech-recognition', 'translator', 'publickey-credentials-get', 'ch-ua-arch',
    'bluetooth', 'compute-pressure', 'focus-without-user-activation',
    'ch-prefers-reduced-transparency', 'deferred-fetch', 'web-app-installation', 'usb',
    'ch-save-data', 'publickey-credentials-create', 'deferred-fetch-minimal', 'ch-downlink',
    'ch-ua-form-factors', 'otp-credentials', 'payment', 'ch-ua', 'ch-ua-model', 'ch-ect',
    'autoplay', 'camera', 'language-detector', 'private-state-token-issuance',
    'digital-credentials-get', 'accelerometer', 'ch-ua-platform-version', 'idle-detection',
    'language-model', 'speaker-selection', 'ch-viewport-height', 'captured-surface-control',
    'local-fonts', 'ch-ua-platform', 'midi', 'ch-ua-full-version', 'xr-spatial-tracking',
    'clipboard-read', 'gamepad', 'display-capture', 'keyboard-map', 'aria-notify',
    'local-network', 'ch-ua-high-entropy-values', 'ch-width', 'ch-prefers-reduced-motion',
    'encrypted-media', 'local-network-access', 'gyroscope', 'serial', 'ch-rtt', 'ch-ua-mobile',
    'window-management', 'unload', 'ch-dpr', 'ch-prefers-color-scheme', 'ch-ua-wow64',
    'fullscreen', 'identity-credentials-get', 'private-state-token-redemption', 'hid',
    'summarizer', 'ch-ua-bitness', 'digital-credentials-create', 'storage-access', 'sync-xhr',
    'ch-device-memory', 'ch-viewport-width', 'picture-in-picture', 'loopback-network',
    'magnetometer', 'clipboard-write', 'media-playback-while-not-visible', 'microphone',
    'semantic-embedder', 'tools',
)

#: Features Chrome delegates to a cross-origin frame even without an allow attribute.
DEFAULT_ALLOWLIST_STAR = frozenset((
    'ch-save-data', 'deferred-fetch-minimal', 'ch-ua', 'private-state-token-issuance',
    'ch-ua-platform', 'focus-without-user-activation', 'gamepad', 'aria-notify',
    'ch-ua-high-entropy-values', 'ch-ua-mobile', 'private-state-token-redemption',
    'storage-access', 'sync-xhr', 'picture-in-picture', 'media-playback-while-not-visible',
))

#: Features a sandboxed frame refuses even when its allow attribute names them.
SANDBOX_DENIED_FEATURES = frozenset(('focus-without-user-activation',))

#: Features Chrome reports in features() but never allows by default.
ALWAYS_DENIED_FEATURES = frozenset(('unload',))


def denied_by_permissions_policy(value, document_url):
    """Features a Permissions-Policy response header refuses for this document."""
    denied = set()
    origin = origin_string(document_url)
    for directive in str(value or '').split(','):
        name, separator, allowlist = directive.partition('=')
        name = name.strip().lower()
        if not separator or name not in FEATURES:
            continue
        allowlist = allowlist.strip()
        if allowlist == '*':
            continue
        if allowlist.startswith('(') and allowlist.endswith(')'):
            items = allowlist[1:-1].split()
        else:
            items = allowlist.split()
        allowed = False
        for item in items:
            token = item.strip("\"'")
            if token in ('*', 'self', origin):
                allowed = True
                break
        if not allowed:
            denied.add(name)
    return denied


def _allow_attribute_features(allow, frame_origin):
    """Features an iframe allow attribute delegates to this frame."""
    frame_origin_text = serialize_origin(frame_origin)
    delegated = set()
    for clause in str(allow or '').split(';'):
        tokens = clause.split()
        if not tokens:
            continue
        feature = tokens[0].lower()
        if feature not in FEATURES:
            continue
        if len(tokens) == 1:
            delegated.add(feature)
            continue
        for item in tokens[1:]:
            token = item.strip("\"'")
            if token in ('*', 'src', frame_origin_text):
                delegated.add(feature)
                break
    return delegated


def frame_denied_features(parent_denied, *, frame_origin, parent_origin, allow='', sandboxed=False):
    """Features a frame cannot use after the container policy and sandbox apply."""
    delegated = _allow_attribute_features(allow, frame_origin)
    cross_origin = frame_origin != parent_origin
    denied = set(parent_denied) | ALWAYS_DENIED_FEATURES
    for feature in FEATURES:
        if feature in denied:
            continue
        if sandboxed and feature in SANDBOX_DENIED_FEATURES:
            denied.add(feature)
        elif cross_origin and feature not in delegated and feature not in DEFAULT_ALLOWLIST_STAR:
            denied.add(feature)
    return denied


@interface('PermissionsPolicy', None)
class PermissionsPolicy:
    """A top-level document and a frame it owns answer the same policy here: the
    features a page can reach without an ``allow`` attribute restricting them.
    """

    def fn_allowsFeature(self, feature=MISSING, *_extra):
        if feature is MISSING:
            raise missing_error('PermissionsPolicy', 'allowsFeature', 1, 0, constructor=False)
        name = str(dom_string(feature))
        realm = getattr(self._services, 'realm_services', None)
        return name in FEATURES and (realm is None or realm.permission_allowed(name))

    def fn_allowedFeatures(self, *_extra):
        return [name for name in FEATURES if self.fn_allowsFeature(name)]

    def fn_features(self, *_extra):
        return list(FEATURES)

    def __init__(self, url="", services=None, **_):
        self._url = str(url or "")
        self._services = services

    def fn_getAllowlistForFeature(self, feature=MISSING, *_extra):
        if feature is MISSING:
            raise missing_error('PermissionsPolicy', 'getAllowlistForFeature', 1, 0,
                                constructor=False)
        name = str(dom_string(feature))
        if not self.fn_allowsFeature(name):
            return []
        # The default allowlist of most features is 'self', which an opaque origin
        # cannot match, and Chrome answers the same way for an unknown name.
        if name not in FEATURES or urlsplit(self._url).scheme.lower() not in _TUPLE_SCHEMES:
            return []
        return ["self"]

__all__ = ["FEATURES", "PermissionsPolicy"]
