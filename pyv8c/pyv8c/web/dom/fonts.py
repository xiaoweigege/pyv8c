"""FontFace and FontFaceSet: the document's font faces.

A face loads when the name it asks for is one this machine has, and the answer is the one
Chromium gives.  ``local()`` names a face by its PostScript name and then by its full name
-- never by family -- and a miss rejects the load with a ``NetworkError`` reading "A network
error occurred."; a source that is not a value list is a different failure, a
``SyntaxError`` reading "The source provided ('...') could not be parsed as a value list.",
and it settles the face the moment it is constructed rather than where it is written.

``FontFaceSet.check`` answers true unless a face in the set is still loading, which is
Chromium's rule and not the one its name suggests: a family no face and no platform knows
is not a false.  ``load`` resolves with the faces it matched, which is an empty list when
the family is the platform's.  Which names exist comes from
:mod:`pyv8c.foundation.system_fonts`: this machine's, or the ones an environment profile
stands in for.
"""
from __future__ import annotations

import re

from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import MISSING, dictionary, dom_string, is_nullish, missing_error
from ...foundation.environment import environment_of
from ...foundation.system_fonts import lookup_in, normalize, table_of
from ..page_errors import NetworkError, PageTypeError, dom_exception, js_error_value
from ..css.parser import parse_declarations
from ..css.stylesheet import stylesheet_source
from .events import EventTarget

__all__ = ["FontFace", "FontFaceSet", "FontData", "css_font_fetches", "remote_font_url"]

#: What a failed load says, worded as Chromium's own error table words it.
_NOT_FOUND = "A network error occurred."

#: What Chromium's font parser says when binary data is not a font.
_INVALID_FONT_DATA = "Invalid font data in ArrayBuffer."

_SFNT_FLAVORS = (b"\x00\x01\x00\x00", b"OTTO", b"true", b"typ1")

def _buffer_source_bytes(value):
    """The bytes when a font source is binary data (a ``BufferSource``), else ``None``."""
    if not isinstance(value, pyv8.JSObject):
        return None
    kind = value._buffer_kind()
    if kind is None:
        return None
    if kind == 'detached':
        return b""
    try:
        return bytes(value)
    except (TypeError, ValueError, AttributeError, IndexError):
        return b""

def _sfnt_directory_valid(data, base):
    """Whether a font table directory at *base* fits the bytes it names."""
    if base + 12 > len(data) or data[base:base + 4] not in _SFNT_FLAVORS:
        return False
    tables = int.from_bytes(data[base + 4:base + 6], "big")
    if tables == 0 or base + 12 + tables * 16 > len(data):
        return False
    for index in range(tables):
        record = base + 12 + index * 16
        offset = int.from_bytes(data[record + 8:record + 12], "big")
        length = int.from_bytes(data[record + 12:record + 16], "big")
        if offset + length > len(data):
            return False
    return True

def _ttc_valid(data):
    """Whether *data* is a font collection whose every face has a valid directory."""
    if len(data) < 12 or data[:4] != b"ttcf":
        return False
    faces = int.from_bytes(data[8:12], "big")
    if faces == 0 or 12 + faces * 4 > len(data):
        return False
    return all(_sfnt_directory_valid(data, int.from_bytes(data[12 + index * 4:16 + index * 4], "big"))
               for index in range(faces))

def _woff_valid(data):
    """Whether *data* is a WOFF 1 font whose table directory fits the file."""
    if len(data) < 44 or data[:4] != b"wOFF" or data[4:8] not in _SFNT_FLAVORS:
        return False
    if int.from_bytes(data[8:12], "big") != len(data):
        return False
    tables = int.from_bytes(data[12:14], "big")
    if tables == 0 or 44 + tables * 20 > len(data):
        return False
    for index in range(tables):
        record = 44 + index * 20
        offset = int.from_bytes(data[record + 4:record + 8], "big")
        compressed = int.from_bytes(data[record + 8:record + 12], "big")
        if offset + compressed > len(data):
            return False
    for start, size in ((24, 28), (36, 40)):
        offset = int.from_bytes(data[start:start + 4], "big")
        length = int.from_bytes(data[size:size + 4], "big")
        if offset and offset + length > len(data):
            return False
    return True

def _woff2_valid(data):
    """Whether *data* is a WOFF 2 font whose header and sizes fit the file."""
    if len(data) < 48 or data[:4] != b"wOF2" or data[4:8] not in _SFNT_FLAVORS + (b"ttcf",):
        return False
    if int.from_bytes(data[8:12], "big") != len(data):
        return False
    tables = int.from_bytes(data[12:14], "big")
    compressed = int.from_bytes(data[20:24], "big")
    if tables == 0 or compressed == 0 or 48 + tables > len(data) or 48 + compressed > len(data):
        return False
    for start, size in ((28, 32), (40, 44)):
        offset = int.from_bytes(data[start:start + 4], "big")
        length = int.from_bytes(data[size:size + 4], "big")
        if offset and offset + length > len(data):
            return False
    return True

def _font_data_valid(data):
    """Whether *data* looks like a font container Chromium's parser would accept."""
    if data[:4] == b"wOFF":
        return _woff_valid(data)
    if data[:4] == b"wOF2":
        return _woff2_valid(data)
    if data[:4] == b"ttcf":
        return _ttc_valid(data)
    return _sfnt_directory_valid(data, 0)

#: A family no face and no platform knows, as opposed to a name the platform resolves.
_GENERIC_FAMILIES = frozenset((
    "serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui", "ui-serif",
    "ui-sans-serif", "ui-monospace", "ui-rounded", "emoji", "math", "fangsong",
))

_FAMILY_KEYWORDS = _GENERIC_FAMILIES | frozenset((
    "inherit", "initial", "unset", "revert", "revert-layer", "default"))
_SINGLE_FAMILY_IDENT = re.compile(r'-?(?:[_A-Za-z\u0080-\U0010ffff])'
                                  r'[_A-Za-z0-9\-\u0080-\U0010ffff]*\Z')


def _serialize_family(value):
    """Serialize the constructor's family as one CSS font-family name."""
    if _SINGLE_FAMILY_IDENT.fullmatch(value) and value.casefold() not in _FAMILY_KEYWORDS:
        return value
    def escape(char):
        if char in ('"', '\\'):
            return '\\' + char
        if ord(char) < 32 or ord(char) == 127:
            return '\\' + format(ord(char), 'x') + ' '
        return char
    return '"' + ''.join(escape(char) for char in value) + '"'

#: One word of an unquoted ``local()`` name: a CSS identifier, which may not carry ``:``.
_IDENTIFIER = re.compile(r"[A-Za-z0-9_\u0080-\U0010ffff-]+\Z")

#: A CSS string escape, as ``local("Noto\\20 Serif")`` writes one.
_ESCAPE = re.compile(r"\\(?:([0-9A-Fa-f]{1,6})[ \t\n]?|(.))", re.S)

#: Everything a font shorthand may put in front of the family, ending with its size.
_FONT_PREFIX = re.compile(
    r"\s*(?:(?:normal|italic|oblique|small-caps|bold|bolder|lighter"
    r"|[0-9]+(?:\.[0-9]+)?)\s+)*"
    r"(?:[0-9.]+(?:px|pt|pc|in|cm|mm|q|em|rem|ex|ch|vw|vh|vmin|vmax|%)"
    r"|xx-small|x-small|small|medium|large|x-large|xx-large|smaller|larger)"
    r"\s*(?:/\s*[^\s,]+)?\s*",
    re.I,
)


def _descriptor(options, name, default):
    value = options.get(name, default) if options is not None else default
    return default if is_nullish(value) else str(value)


def _end_of_string(text):
    """The index just past the closing quote of a CSS string, or ``None``."""
    quote = text[:1]
    index = 1
    while index < len(text):
        if text[index] == "\\":
            index += 2
            continue
        if text[index] == quote:
            return index + 1
        index += 1
    return None


def _unquote(text):
    """A CSS string without its quotes, with its escapes resolved."""
    return _ESCAPE.sub(
        lambda match: (chr(int(match.group(1), 16)) if match.group(1) else match.group(2)),
        text[1:-1],
    )


def _match_paren(text, start):
    """``(inner, rest)`` for the parenthesized group whose content starts at *start*."""
    depth = 1
    quote = ""
    index = start
    while index < len(text):
        char = text[index]
        if quote:
            if char == "\\":
                index += 2
                continue
            if char == quote:
                quote = ""
        elif char in "\"'":
            quote = char
        elif char == "(":
            depth += 1
        elif char == ")":
            depth -= 1
            if depth == 0:
                return text[start:index], text[index + 1:]
        index += 1
    return None


def _take_function(text, name):
    """``(inner, rest)`` for ``name(...)`` at the start of *text*, or ``None``."""
    if text[:len(name)].lower() != name or text[len(name):len(name) + 1] != "(":
        return None
    return _match_paren(text, len(name) + 1)


def _local_name(inner):
    """The name a ``local()`` holds: a string as written, or an identifier sequence."""
    text = inner.strip()
    if text[:1] in ("\"", "'"):
        end = _end_of_string(text)
        return None if end != len(text) else _unquote(text)
    words = text.split()
    if not words or not all(_IDENTIFIER.match(word) for word in words):
        return None
    return " ".join(words)


def _take_local(text):
    """``(("local", name), rest)`` for a ``local()`` source, or ``None``."""
    taken = _take_function(text, "local")
    if taken is None:
        return None
    name = _local_name(taken[0])
    return None if name is None else (("local", name), taken[1])


def _take_url(text):
    """``(("url", address), rest)`` for a ``url()`` source with its optional hints."""
    taken = _take_function(text, "url")
    if taken is None:
        return None
    inner = taken[0].strip()
    address = _unquote(inner) if inner[:1] in ("\"", "'") else inner
    if not address:
        return None
    rest = taken[1]
    while True:
        following = None
        for hint in ("format", "tech"):
            following = _take_function(rest.lstrip(), hint)
            if following is not None:
                break
        if following is None:
            return (("url", address), rest)
        rest = following[1]


def _take_string(text):
    """``(("url", value), rest)`` for a bare string source, which CSS reads as a url."""
    if text[:1] not in ("\"", "'"):
        return None
    end = _end_of_string(text)
    return None if end is None else (("url", _unquote(text[:end])), text[end:])


def _parse_sources(source):
    """A ``src`` descriptor as ``((kind, value), ...)``, or ``None`` if it is not a value list.

    Chromium parses this with the CSS parser and refuses anything it does not understand,
    including a ``local()`` name carrying a colon; a refusal is kept as the face's error
    rather than raised, so an unparseable face still exists and fails when it is awaited.
    """
    rest = str(source).strip()
    if not rest:
        return None
    sources = []
    while rest:
        taken = _take_local(rest) or _take_url(rest) or _take_string(rest)
        if taken is None:
            return None
        item, rest = taken
        sources.append(item)
        rest = rest.lstrip()
        if not rest:
            break
        if rest[:1] != ",":
            return None
        rest = rest[1:].strip()
    return tuple(sources) if sources else None


def _source_error(source):
    """The refusal Chromium gives an unparseable ``src``: a ``SyntaxError``, not a TypeError."""
    return dom_exception(
        "SyntaxError",
        f"The source provided ('{source}') could not be parsed as a value list.")


def _font_error(member, value):
    """The refusal Chromium gives a font shorthand it cannot read."""
    return dom_exception(
        "SyntaxError", f"Could not resolve '{value}' as a font.")


def _font_families(shorthand):
    """The family list of a CSS font shorthand, or ``None`` when it is not one.

    A shorthand needs a size before its first family, so ``check('Arial')`` is a refusal
    and ``check('16px Arial')`` is not; the families after a comma carry no size of their
    own, which is what a CSS value list means by writing it that way.
    """
    text = str(shorthand).strip()
    if not text:
        return None
    families = []
    for index, part in enumerate(text.split(",")):
        if index == 0:
            match = _FONT_PREFIX.match(part)
            if match is None:
                return None
            name = part[match.end():].strip()
        else:
            name = part.strip()
        if name[:1] in ("\"", "'"):
            if _end_of_string(name) != len(name):
                return None
            name = _unquote(name)
        if not name:
            return None
        families.append(name)
    return tuple(families) if families else None


#: One ``@font-face`` block, which is the only at-rule this set cares about.
_FONT_FACE_RULE = re.compile(r"@font-face\s*\{([^{}]*)\}", re.I)


def _font_face_rules(document):
    """The document's ``@font-face`` rules as ``(family, source, style, weight, range)``.

    Cached on ``style_version``, the marker the cascade already bumps whenever a style
    element is added, removed or edited, so a page that rewrites its sheet is read once.
    """
    if document is None:
        return ()
    version = getattr(document, "style_version", 0)
    cached = getattr(document, "_font_face_cache", None)
    if cached is not None and cached[0] == version:
        return cached[1]
    rules = []
    for node in document._descendants():
        source = stylesheet_source(node)
        if not source:
            continue
        for block in _FONT_FACE_RULE.findall(source):
            declared = {name: value for name, value, _priority in parse_declarations(block)}
            family = declared.get("font-family", "").strip().strip("\"'")
            face_source = declared.get("src", "").strip()
            if family and face_source:
                rules.append((family, face_source, declared.get("font-style", ""),
                              declared.get("font-weight", ""),
                              declared.get("unicode-range", "")))
    document._font_face_cache = (version, tuple(rules))
    return tuple(rules)


@interface('FontFace', None)
class FontFace:
    def __init__(self, family=MISSING, source=MISSING, descriptors=None, *_extra,
                 services=pyv8.Undefined, _realm=None, **_):
        if family is MISSING or source is MISSING:
            raise missing_error('FontFace', 'FontFace', 2,
                                0 if family is MISSING else 1, constructor=True)
        self._services = services if services is not pyv8.Undefined else _realm
        self._family = str(dom_string(family))
        binary = _buffer_source_bytes(source)
        self._source = "" if binary is not None else str(source)
        options = dictionary(descriptors, name="FontFaceDescriptors") if not is_nullish(descriptors) else None
        self._style = _descriptor(options, "style", "normal")
        self._weight = _descriptor(options, "weight", "normal")
        # Blink exposes width and stretch as aliases of the same descriptor.
        self._stretch = (_descriptor(options, "width", "normal")
                         if options is not None and "width" in options else
                         _descriptor(options, "stretch", "normal"))
        self._variant = _descriptor(options, "variant", "normal")
        self._unicode_range = _descriptor(options, "unicodeRange", "U+0-10FFFF")
        self._ascent_override = _descriptor(options, "ascentOverride", "normal")
        self._descent_override = _descriptor(options, "descentOverride", "normal")
        self._line_gap_override = _descriptor(options, "lineGapOverride", "normal")
        self._size_adjust = _descriptor(options, "sizeAdjust", "100%")
        self._feature_settings = _descriptor(options, "featureSettings", "normal")
        self._variation_settings = _descriptor(options, "variationSettings", "normal")
        self._display = _descriptor(options, "display", "auto")
        #: A source Chromium cannot parse is an error before the face is ever loaded;
        #: binary font data is parsed where it stands, as Blink's font loader does.
        if binary is not None:
            self._sources = None
            self._error = None if _font_data_valid(binary) else dom_exception("SyntaxError", _INVALID_FONT_DATA)
            self._status = "loaded" if self._error is None else "error"
        else:
            self._sources = _parse_sources(self._source)
            self._error = None if self._sources is not None else _source_error(self._source)
            self._status = "unloaded" if self._sources is not None else "error"
        self._loaded = None
        self._resolve = None
        self._reject = None

    def get_family(self):
        return self._family if getattr(self, '_css_connected', False) else _serialize_family(self._family)
    def get_style(self): return self._style
    def _touch_layout(self):
        document = getattr(self, "_layout_document", None)
        if document is not None:
            document._invalidate_layout()

    def set_style(self, value): self._style = str(dom_string(value)); self._touch_layout()
    def get_weight(self): return self._weight
    def set_weight(self, value): self._weight = str(dom_string(value)); self._touch_layout()
    def get_stretch(self): return self._stretch
    def set_stretch(self, value): self._stretch = str(dom_string(value)); self._touch_layout()
    def get_width(self): return self._stretch
    def set_width(self, value): self.set_stretch(value)
    def get_variant(self): return self._variant
    def set_variant(self, value): self._variant = str(dom_string(value)); self._touch_layout()
    def get_ascentOverride(self): return self._ascent_override
    def set_ascentOverride(self, value):
        self._ascent_override = str(dom_string(value))
        self._touch_layout()
    def get_descentOverride(self): return self._descent_override
    def set_descentOverride(self, value):
        self._descent_override = str(dom_string(value))
        self._touch_layout()
    def get_lineGapOverride(self): return self._line_gap_override
    def set_lineGapOverride(self, value):
        self._line_gap_override = str(dom_string(value))
        self._touch_layout()
    def get_sizeAdjust(self): return self._size_adjust
    def set_sizeAdjust(self, value):
        self._size_adjust = str(dom_string(value))
        self._touch_layout()
    def get_unicodeRange(self): return self._unicode_range
    def set_unicodeRange(self, value): self._unicode_range = str(dom_string(value)); self._touch_layout()
    def get_featureSettings(self): return self._feature_settings
    def set_featureSettings(self, value): self._feature_settings = str(dom_string(value)); self._touch_layout()
    def get_variationSettings(self): return self._variation_settings
    def set_variationSettings(self, value): self._variation_settings = str(dom_string(value)); self._touch_layout()
    def get_display(self): return self._display
    def set_display(self, value): self._display = str(dom_string(value)); self._touch_layout()
    def get_status(self): return self._status

    def _table(self):
        """The faces to answer with: the environment's, or this machine's."""
        return table_of(environment_of(self._services))

    def _available(self):
        """Whether any source can be satisfied, in the order the sources were written.

        A ``local()`` source asks the machine. A ``url()`` source is not fetched by this
        method: the face still settles as loaded, and a used face in an external sheet is
        fetched separately by the document resource pipeline.
        """
        table = self._table()
        for kind, value in self._sources:
            if kind == "url":
                return True
            if lookup_in(table, value) is not None:
                return True
        return False

    def _begin(self):
        """Decide the load now; the promise settles in a task, as Chromium settles it."""
        if not self._available():
            self._error = NetworkError(_NOT_FOUND)
            self._status = "error"
        else:
            self._status = "loaded"
        document = getattr(self, "_layout_document", None)
        if document is not None:
            document._invalidate_layout()
        if self._resolve is None:
            return
        post = getattr(self._services, "post_task", None)
        if post is None:
            self._finish()
        else:
            post(self._finish)

    def _finish(self):
        if self._status == "error":
            self._reject(js_error_value(self._error))
        else:
            self._resolve(self)

    def get_loaded(self):
        if self._loaded is None:
            if self._services is None:
                return pyv8.Undefined
            self._loaded, self._resolve, self._reject = self._services.realm_services.make_promise()
            # A face already settled settles the promise with it, wherever it is asked for.
            if self._status == "loaded":
                self._resolve(self)
            elif self._status == "error":
                self._reject(js_error_value(self._error))
        return self._loaded

    def fn_load(self, *_extra):
        if not isinstance(self, FontFace):
            from ...foundation.promises import make_promise
            promise, _, reject = make_promise(pyv8.current_context())
            reject(js_error_value(PageTypeError("Illegal invocation")))
            return promise
        if self._status == "unloaded":
            self._begin()
        return self.get_loaded()


@interface('FontFaceSet', 'EventTarget')
class FontFaceSet(EventTarget):
    #: ``keys``/``values``/``entries`` and ``Symbol.iterator`` hand out pairs from here.
    __idl_overrides__ = {
        "interface": {
            "length": 0,
        }
    }

    def __init__(self, *_extra, services=pyv8.Undefined, _realm=None, document=None, **kw):
        if services is pyv8.Undefined:
            services = None
        super().__init__(services=services or _realm, **kw)
        #: The document whose ``@font-face`` rules are part of this set, when there is one.
        self._document = document
        self._faces = []
        self._ready = None

    def _css_faces(self):
        """The faces the document's own ``@font-face`` rules declare, before any added one.

        They are the set's own faces as far as a page can tell: ``size`` counts them,
        iteration lists them first, and ``load`` settles them like any other, which is
        what Chromium's CSS-connected list means.
        """
        if self._document is None:
            return ()
        version = getattr(self._document, "style_version", 0)
        cached = getattr(self, "_css_faces_cache", None)
        if cached is not None and cached[0] == version:
            return cached[1]
        faces = []
        for family, source, style, weight, unicode_range in _font_face_rules(self._document):
            face = FontFace(family, source, services=self._services)
            face._css_connected = True
            if style:
                face.set_style(style)
            if weight:
                face.set_weight(weight)
            if unicode_range:
                face.set_unicodeRange(unicode_range)
            faces.append(face)
        self._css_faces_cache = (version, tuple(faces))
        return tuple(faces)

    def _all_faces(self):
        return self._css_faces() + tuple(self._faces)

    def _face_argument(self, value, member):
        if not isinstance(value, FontFace):
            raise PageTypeError(f"Failed to execute '{member}' on 'FontFaceSet': "
                              "parameter 1 is not of type 'FontFace'.")
        return value

    def _platform_family(self, family):
        """Whether the platform resolves a family, which ``check`` counts as answerable."""
        key = normalize(family)
        return any(normalize(record.family) == key for record in self._table())

    def _table(self):
        return table_of(environment_of(self._services))

    def _matching(self, family):
        key = normalize(family)
        return tuple(face for face in self._all_faces() if normalize(face._family) == key)

    def get_status(self):
        return "loading" if any(face.get_status() == "loading" for face in self._all_faces()) \
            else "loaded"
    def get_size(self): return len(self._all_faces())
    def get_ready(self):
        if self._ready is None:
            self._ready = (self._services.realm_services.promise_resolve(self)
                           if self._services is not None else pyv8.Undefined)
        return self._ready
    def get_onloading(self): return self._get_handler("loading")
    def set_onloading(self, value): self._set_handler("loading", value)
    def get_onloadingdone(self): return self._get_handler("loadingdone")
    def set_onloadingdone(self, value): self._set_handler("loadingdone", value)
    def get_onloadingerror(self): return self._get_handler("loadingerror")
    def set_onloadingerror(self, value): self._set_handler("loadingerror", value)

    def fn_add(self, face=MISSING, *_extra):
        if face is MISSING:
            raise missing_error('FontFaceSet', 'add', 1, 0, constructor=False)
        face = self._face_argument(face, 'add')
        if face not in self._faces:
            self._faces.append(face)
            face._layout_document = self._document
            if self._document is not None:
                self._document._invalidate_layout()
        return self

    def fn_delete(self, face=MISSING, *_extra):
        if face is MISSING:
            raise missing_error('FontFaceSet', 'delete', 1, 0, constructor=False)
        face = self._face_argument(face, 'delete')
        if face in self._faces:
            self._faces.remove(face)
            face._layout_document = None
            if self._document is not None:
                self._document._invalidate_layout()
            return True
        return False

    def fn_clear(self, *_extra):
        for face in self._faces:
            face._layout_document = None
        if self._faces and self._document is not None:
            self._document._invalidate_layout()
        self._faces.clear()

    def fn_has(self, face=MISSING, *_extra):
        if face is MISSING:
            raise missing_error('FontFaceSet', 'has', 1, 0, constructor=False)
        return self._face_argument(face, 'has') in self._all_faces()

    def fn_check(self, font=MISSING, text=MISSING, *_extra):
        if font is MISSING:
            raise missing_error('FontFaceSet', 'check', 1, 0, constructor=False)
        shorthand = str(dom_string(font))
        families = _font_families(shorthand)
        if families is None:
            raise _font_error('check', shorthand)
        for family in families:
            if normalize(family) in _GENERIC_FAMILIES or self._platform_family(family):
                continue
            faces = self._matching(family)
            # An unknown family needs no download; only a matching face can block.
            if any(face.get_status() != "loaded" for face in faces):
                return False
        return True

    def fn_load(self, font=MISSING, text=MISSING, *_extra):
        if font is MISSING:
            raise missing_error('FontFaceSet', 'load', 1, 0, constructor=False)
        shorthand = str(dom_string(font))
        families = _font_families(shorthand)
        if self._services is None:
            return pyv8.Undefined
        if families is None:
            error = _font_error('load', shorthand)
            promise, _resolve, reject = self._services.realm_services.make_promise()
            reject(js_error_value(error))
            return promise
        faces = []
        for family in families:
            for face in self._matching(family):
                if face not in faces:
                    faces.append(face)
        for face in faces:
            face.fn_load()
        return self._services.realm_services.promise_resolve(faces)

    def __v8_iteration_source__(self):
        items = iter(tuple((face, face) for face in self._all_faces()))
        return lambda: next(items, None)


def font_entries(environment=None, selected=None):
    """The faces ``queryLocalFonts`` hands out: the ones that can name themselves.

    Chromium's enumeration skips a face with no PostScript name and one with no style, and
    a caller may ask for a subset by PostScript name.  The table keeps one face per
    PostScript name already, so this applies those two filters and nothing more.
    """
    wanted = None if selected is None else {str(name) for name in selected}
    entries = []
    for record in table_of(environment):
        if not record.postscript_name or not record.style:
            continue
        if wanted is not None and record.postscript_name not in wanted:
            continue
        entries.append(FontData(record.postscript_name, record.full_name,
                                record.family, record.style))
    return entries


@interface('FontData', None)
class FontData:
    """One face as ``queryLocalFonts`` reports it: four names, and never a file."""

    def __init__(self, postscript_name="", full_name="", family="", style="", **_):
        self._postscript_name = str(postscript_name)
        self._full_name = str(full_name)
        self._family = str(family)
        self._style = str(style)

    def get_postscriptName(self): return self._postscript_name
    def get_fullName(self): return self._full_name
    def get_family(self): return self._family
    def get_style(self): return self._style


#: CSS Fonts format keywords this engine will request. ``format('ttf')`` is not one of them.
_SUPPORTED_FONT_FORMATS = frozenset({"woff", "woff2", "truetype", "opentype", "collection"})

_FONT_FACE_BLOCK = re.compile(r"@font-face\b[^{]*\{[^{}]*\}", re.I)


def _skip_css_noise(text):
    """Drop leading space and ``/* */`` comments so the next source can be read."""
    rest = str(text).lstrip()
    while rest.startswith("/*"):
        end = rest.find("*/")
        if end < 0:
            return ""
        rest = rest[end + 2:].lstrip()
    return rest


def _format_keyword(inner):
    text = str(inner).strip()
    if text[:1] in ("\"", "'"):
        end = _end_of_string(text)
        if end is None:
            return ""
        text = _unquote(text[:end])
    return text.strip().casefold()


def _formats_of(rest):
    """``(formats, rest)`` after consuming ``format()`` and ignoring ``tech()``."""
    formats = []
    while True:
        stripped = _skip_css_noise(rest)
        taken = _take_function(stripped, "format")
        if taken is not None:
            formats.append(_format_keyword(taken[0]))
            rest = taken[1]
            continue
        taken = _take_function(stripped, "tech")
        if taken is not None:
            rest = taken[1]
            continue
        return tuple(formats), rest


def _source_supported(formats):
    if not formats:
        return True
    return any(item in _SUPPORTED_FONT_FORMATS for item in formats)


def _take_url_address(text):
    """``(("url", address), rest)`` for ``url()``, leaving format hints on *rest*."""
    taken = _take_function(text, "url")
    if taken is None:
        return None
    inner = taken[0].strip()
    address = _unquote(inner) if inner[:1] in ("\"", "'") else inner
    if not address:
        return None
    return (("url", address), taken[1])


def _advance_list(rest):
    rest = _skip_css_noise(rest)
    if rest[:1] != ",":
        return ""
    return _skip_css_noise(rest[1:])


def remote_font_url(src, table):
    """The first remote URL Chrome would fetch for *src*, or ``None``.

    A ``local()`` the table can name stops the list: the face is already installed.
    ``format('ttf')`` is not a CSS format keyword, so that source is skipped. A source
    with no ``format()`` hint is accepted. ``tech()`` is ignored.
    """
    rest = _skip_css_noise(src)
    while rest:
        local = _take_local(rest)
        if local is not None:
            if lookup_in(table, local[0][1]) is not None:
                return None
            formats, after = _formats_of(local[1])
            del formats
            rest = _advance_list(after)
            continue
        remote = _take_url_address(rest) or _take_string(rest)
        if remote is None:
            return None
        formats, after = _formats_of(remote[1])
        if _source_supported(formats):
            return remote[0][1]
        rest = _advance_list(after)
    return None


def _weight_number(value):
    text = str(value or "").strip().casefold()
    if not text or text in ("normal", "regular"):
        return 400
    if text == "bold":
        return 700
    if re.fullmatch(r"[0-9]+", text):
        return int(text)
    if re.fullmatch(r"[0-9]+\.[0-9]+", text):
        number = float(text)
        return int(number) if number.is_integer() else number
    return None


def _style_kind(value):
    text = str(value or "").strip().casefold()
    if not text or text == "normal":
        return "normal"
    if text == "italic" or text.startswith("oblique"):
        return "italic"
    return None


def _family_names(value):
    names = []
    for part in str(value).split(","):
        name = part.strip()
        if name[:1] in ("\"", "'"):
            end = _end_of_string(name)
            if end != len(name):
                continue
            name = _unquote(name).strip()
        if name:
            names.append(name.casefold())
    return names


def _face_family(value):
    """One ``@font-face`` family. The name is not a comma-separated list."""
    text = str(value or "").strip()
    if text[:1] in ("\"", "'"):
        end = _end_of_string(text)
        if end == len(text):
            text = _unquote(text).strip()
    return text.casefold()


def _declaration_bodies(css):
    stripped = _FONT_FACE_BLOCK.sub(" ", css or "")
    bodies = []
    for chunk in stripped.split("}"):
        start = chunk.rfind("{")
        bodies.append(chunk[start + 1:] if start >= 0 else chunk)
    return bodies


def _collect_used_block(block, used):
    declared = {name: value for name, value, _priority in parse_declarations(block)}
    family = declared.get("font-family")
    if not family:
        return
    weight = _weight_number(declared.get("font-weight", ""))
    style = _style_kind(declared.get("font-style", ""))
    if weight is None or style is None:
        return
    for name in _family_names(family):
        used.add((name, weight, style))


def _used_faces(document):
    used = set()
    for node in document._descendants():
        source = stylesheet_source(node)
        if source:
            for body in _declaration_bodies(source):
                _collect_used_block(body, used)
        attributes = getattr(node, "attributes", None)
        inline = attributes.get("style") if isinstance(attributes, dict) else None
        if inline:
            _collect_used_block(str(inline), used)
    return used


def css_font_fetches(document, table):
    """``(link_node, raw_url)`` for each used face on an external stylesheet.

    Only the first supported remote source of a matching ``(family, weight, style)``
    is returned. An unused family, a ``local()`` hit, and ``format('ttf')`` contribute
    nothing. Inline ``<style>`` faces are not fetched here.
    """
    if document is None:
        return []
    used = _used_faces(document)
    if not used:
        return []
    found = []
    for node in document._descendants():
        if str(getattr(node, "localName", "") or "").lower() != "link":
            continue
        source = stylesheet_source(node)
        if not source:
            continue
        for block in _FONT_FACE_RULE.findall(source):
            declared = {name: value for name, value, _priority in parse_declarations(block)}
            family = _face_family(declared.get("font-family", ""))
            src = declared.get("src", "").strip()
            if not family or not src:
                continue
            weight = _weight_number(declared.get("font-weight", ""))
            style = _style_kind(declared.get("font-style", ""))
            if weight is None or style is None:
                continue
            if (family, weight, style) not in used:
                continue
            url = remote_font_url(src, table)
            if url:
                found.append((node, url))
    return found
