"""The CSS.supports() API and condition parser."""
import re
from ...idl import interface
from ...foundation.arguments import MISSING, dom_string
from .parser import valid_color
from .properties import _canonical, supported


_IDENT = r"-?[A-Za-z_][A-Za-z0-9_-]*"
_DECLARATION_NAME = re.compile(r"--[A-Za-z0-9_-]+|-?[A-Za-z_][A-Za-z0-9_-]*")
_ATTRIBUTE_RE = re.compile(
    rf"^\s*{_IDENT}\s*(?:[~|^$*]?=\s*(?:{_IDENT}|\"[^\"]*\"|'[^']*')\s*)?$")
#: Pseudo names Chrome accepts; an unknown one makes the selector a parse error.
_PSEUDO_CLASSES = frozenset((
    "active", "any-link", "checked", "default", "defined", "dir", "disabled",
    "empty", "enabled", "first-child", "first-of-type", "focus", "focus-visible",
    "focus-within", "fullscreen", "has", "host", "hover", "in-range", "indeterminate",
    "invalid", "is", "lang", "last-child", "last-of-type", "link", "modal",
    "not", "nth-child", "nth-last-child", "nth-last-of-type", "nth-of-type",
    "only-child", "only-of-type", "optional", "out-of-range", "placeholder-shown",
    "popover-open", "read-only", "read-write", "required", "root", "scope",
    "target", "user-invalid", "valid", "visited", "where",
))
_PSEUDO_ELEMENTS = frozenset((
    "after", "backdrop", "before", "cue", "file-selector-button", "first-letter",
    "first-line", "marker", "part", "placeholder", "selection", "slotted",
))
_SELECTOR_ARGUMENT_PSEUDOS = frozenset(("has", "is", "not", "where"))


def _balanced_end(text, start, opening, closing):
    depth, quote = 0, None
    for index in range(start, len(text)):
        char = text[index]
        if quote is not None:
            if char == quote:
                quote = None
            continue
        if char in "\"'":
            quote = char
        elif char == opening:
            depth += 1
        elif char == closing:
            depth -= 1
            if depth == 0:
                return index
    return None


def _compound_supported(text):
    if not text:
        return False
    index = 0
    match = re.match(r"\*|" + _IDENT, text)
    if match is not None:
        index = match.end()
    while index < len(text):
        char = text[index]
        if char in ".#":
            match = re.match(_IDENT, text[index + 1:])
            if match is None:
                return False
            index += 1 + match.end()
        elif char == "[":
            end = _balanced_end(text, index, "[", "]")
            if end is None or not _ATTRIBUTE_RE.match(text[index + 1:end]):
                return False
            index = end + 1
        elif char == ":":
            element = text.startswith("::", index)
            start = index + (2 if element else 1)
            match = re.match(_IDENT, text[start:])
            if match is None:
                return False
            name = match.group(0).lower()
            index = start + match.end()
            if index < len(text) and text[index] == "(":
                end = _balanced_end(text, index, "(", ")")
                if end is None:
                    return False
                inner = text[index + 1:end]
                if name in _SELECTOR_ARGUMENT_PSEUDOS:
                    if not _selector_supported(inner):
                        return False
                elif not inner.strip():
                    return False
                index = end + 1
            elif element:
                if name not in _PSEUDO_ELEMENTS:
                    return False
            elif name not in _PSEUDO_CLASSES:
                return False
        else:
            return False
    return index > 0


def _split_compounds(text):
    parts, current, depth, quote = [], [], 0, None
    for char in text.strip():
        if quote is not None:
            current.append(char)
            if char == quote:
                quote = None
            continue
        if char in "\"'":
            quote = char
            current.append(char)
        elif char in "([":
            depth += 1
            current.append(char)
        elif char in ")]":
            depth -= 1
            current.append(char)
        elif depth == 0 and (char.isspace() or char in ">+~"):
            if current:
                parts.append("".join(current))
                current = []
            if not char.isspace():
                parts.append(char)
        else:
            current.append(char)
    if current:
        parts.append("".join(current))
    return parts


def _selector_group_supported(text):
    parts = _split_compounds(text)
    if not parts:
        return False
    previous = None
    for part in parts:
        if part in (">", "+", "~"):
            if previous is None or previous in (">", "+", "~"):
                return False
        elif not _compound_supported(part):
            return False
        previous = part
    return previous not in (">", "+", "~")


def _selector_supported(selector):
    text = str(selector).strip()
    if not text:
        return False
    depth, quote, current, groups = 0, None, [], []
    for char in text:
        if quote is not None:
            current.append(char)
            if char == quote:
                quote = None
            continue
        if char in "\"'":
            quote = char
            current.append(char)
        elif char in "([":
            depth += 1
            current.append(char)
        elif char in ")]":
            depth -= 1
            if depth < 0:
                return False
            current.append(char)
        elif char == "," and depth == 0:
            groups.append("".join(current))
            current = []
        else:
            current.append(char)
    if depth or quote is not None:
        return False
    groups.append("".join(current))
    return all(_selector_group_supported(group.strip()) for group in groups)


_UNSUPPORTED, _SUPPORTED, _FAILURE = 0, 1, 2


def _negate(result):
    if result == _SUPPORTED:
        return _UNSUPPORTED
    if result == _UNSUPPORTED:
        return _SUPPORTED
    return result


def _conjunction(left, right):
    if left == _FAILURE or right == _FAILURE:
        return _FAILURE
    return _SUPPORTED if left == _SUPPORTED and right == _SUPPORTED else _UNSUPPORTED


def _disjunction(left, right):
    if left == _FAILURE or right == _FAILURE:
        return _FAILURE
    return _SUPPORTED if left == _SUPPORTED or right == _SUPPORTED else _UNSUPPORTED


class _Stream:
    """The token cursor Blink's CSSSupportsParser walks."""

    __slots__ = ("text", "index")

    def __init__(self, text):
        self.text, self.index = text, 0

    def skip(self):
        while self.index < len(self.text) and self.text[self.index].isspace():
            self.index += 1

    def peek(self):
        return self.text[self.index] if self.index < len(self.text) else ""

    def ident(self):
        match = re.match(_IDENT, self.text[self.index:])
        # An identifier immediately followed by '(' is a function token, not a keyword.
        if match is None or self.text[self.index + match.end():].startswith("("):
            return ""
        return match.group(0).lower()

    def at_ident(self, name):
        return self.ident() == name

    def take_ident(self):
        name = self.ident()
        if name:
            self.index += len(name)
        return name

    def take_if_ident(self, name):
        if not self.at_ident(name):
            return False
        self.index += len(name)
        return True

    def take_function(self):
        match = re.match(_IDENT + r"\(", self.text[self.index:])
        if match is None:
            return None
        self.index += match.end()
        return match.group(0)[:-1].lower()

    def take_block(self):
        """Consume a balanced close for an opening parenthesis already consumed."""
        start, depth, quote = self.index, 1, None
        while self.index < len(self.text):
            char = self.text[self.index]
            if quote is not None:
                if char == quote:
                    quote = None
            elif char in "\"'":
                quote = char
            elif char == "(":
                depth += 1
            elif char == ")":
                depth -= 1
                if depth == 0:
                    self.index += 1
                    return self.text[start:self.index - 1]
            self.index += 1
        return None


def _consume_condition(stream):
    stream.skip()
    if stream.take_if_ident("not"):
        return _negate(_consume_in_parens(stream))
    result = _consume_in_parens(stream)
    if stream.at_ident("and"):
        while stream.take_if_ident("and"):
            result = _conjunction(result, _consume_in_parens(stream))
    elif stream.at_ident("or"):
        while stream.take_if_ident("or"):
            result = _disjunction(result, _consume_in_parens(stream))
    return result


def _consume_in_parens(stream):
    stream.skip()
    if stream.peek() == "(":
        saved = stream.index
        stream.index += 1
        inner = _consume_condition(stream)
        stream.skip()
        if inner != _FAILURE and stream.peek() == ")":
            stream.index += 1
            stream.skip()
            return inner
        stream.index = saved
    if _consume_feature(stream):
        return _SUPPORTED
    if _consume_general_enclosed(stream):
        return _UNSUPPORTED
    return _FAILURE


#: `IsSupportedKeywordFormat` / `IsSupportedKeywordTech` as Chrome 155 answers them.
_FONT_FORMATS = frozenset(("collection", "opentype", "truetype", "woff", "woff2"))
_FONT_TECHS = frozenset((
    "color-cbdt", "color-colrv0", "color-colrv1", "color-sbix",
    "features-aat", "features-opentype", "palettes", "variations",
))
_AT_RULES = frozenset((
    "container", "font-face", "import", "keyframes", "layer", "media", "namespace",
    "page", "property", "scope", "supports",
))


def _consume_feature(stream):
    saved = stream.index
    name = stream.take_function()
    if name == "selector":
        inner = stream.take_block()
        if inner is not None and _selector_supported(inner):
            stream.skip()
            return True
        stream.index = saved
        return False
    if name in ("font-format", "font-tech"):
        inner = stream.take_block()
        known = _FONT_FORMATS if name == "font-format" else _FONT_TECHS
        if inner is not None and inner.strip().lower() in known:
            stream.skip()
            return True
        stream.index = saved
        return False
    if name == "at-rule":
        inner = stream.take_block()
        match = None if inner is None else re.match(r"@([A-Za-z-]+)\s*$", inner.strip())
        if match is not None and match.group(1).lower() in _AT_RULES:
            stream.skip()
            return True
        stream.index = saved
        return False
    if name is not None:
        stream.index = saved
    if stream.peek() == "(":
        saved = stream.index
        stream.index += 1
        if _consume_declaration(stream):
            stream.skip()
            if stream.peek() == ")":
                stream.index += 1
                stream.skip()
                return True
        stream.index = saved
    return False


#: Keywords every property accepts as a whole value.
_CSS_WIDE_KEYWORDS = frozenset(("inherit", "initial", "unset", "revert", "revert-layer"))

#: Properties whose value is a fixed set of keywords.
_SINGLE_KEYWORDS = {
    "position": frozenset(("static", "relative", "absolute", "fixed", "sticky",
                           "-webkit-sticky")),
    "visibility": frozenset(("visible", "hidden", "collapse")),
    "float": frozenset(("none", "left", "right", "inline-start", "inline-end")),
    "clear": frozenset(("none", "left", "right", "both", "inline-start", "inline-end")),
    "box-sizing": frozenset(("content-box", "border-box")),
    "direction": frozenset(("ltr", "rtl")),
    "text-transform": frozenset(("none", "capitalize", "uppercase", "lowercase",
                                 "full-width", "full-size-kana", "math-auto")),
    "pointer-events": frozenset(("auto", "none", "visiblePainted", "visibleFill",
                                 "visibleStroke", "visible", "painted", "fill",
                                 "stroke", "bounding-box", "all")),
    "user-select": frozenset(("auto", "text", "none", "contain", "all")),
    "resize": frozenset(("none", "both", "horizontal", "vertical", "block", "inline")),
    "object-fit": frozenset(("fill", "contain", "cover", "none", "scale-down")),
    "flex-direction": frozenset(("row", "row-reverse", "column", "column-reverse")),
    "flex-wrap": frozenset(("nowrap", "wrap", "wrap-reverse")),
    "justify-content": frozenset(("normal", "stretch", "center", "start", "end",
                                  "flex-start", "flex-end", "self-start", "self-end",
                                  "left", "right", "space-between", "space-around",
                                  "space-evenly", "baseline", "safe", "unsafe",
                                  "anchor-center")),
    "align-items": frozenset(("normal", "stretch", "center", "start", "end",
                              "flex-start", "flex-end", "self-start", "self-end",
                              "baseline", "first", "last", "safe", "unsafe",
                              "anchor-center")),
    "align-self": frozenset(("auto", "normal", "stretch", "center", "start", "end",
                             "flex-start", "flex-end", "self-start", "self-end",
                             "baseline", "first", "last", "safe", "unsafe",
                             "anchor-center")),
    "align-content": frozenset(("normal", "stretch", "center", "start", "end",
                                "flex-start", "flex-end", "baseline", "space-between",
                                "space-around", "space-evenly", "safe", "unsafe",
                                "anchor-center")),
    "border-collapse": frozenset(("collapse", "separate")),
    "table-layout": frozenset(("auto", "fixed")),
    "list-style-position": frozenset(("inside", "outside")),
    "border-top-style": frozenset(("none", "hidden", "dotted", "dashed", "solid",
                                   "double", "groove", "ridge", "inset", "outset")),
    "font-style": frozenset(("normal", "italic", "oblique")),
    "white-space": frozenset(("normal", "nowrap", "pre", "pre-wrap", "pre-line",
                              "break-spaces", "collapse", "preserve", "preserve nowrap",
                              "preserve wrap", "preserve-breaks", "wrap")),
    "text-align": frozenset(("start", "end", "left", "right", "center", "justify",
                             "match-parent", "justify-all", "-webkit-left",
                             "-webkit-right", "-webkit-center", "-webkit-match-parent")),
    "background-attachment": frozenset(("scroll", "fixed", "local")),
    "background-clip": frozenset(("border-box", "padding-box", "content-box", "text")),
    "background-origin": frozenset(("border-box", "padding-box", "content-box")),
    "isolation": frozenset(("auto", "isolate")),
    "overflow-wrap": frozenset(("normal", "break-word", "anywhere")),
    "word-break": frozenset(("normal", "break-all", "keep-all", "auto-phrase")),
}
for _side in ("top", "right", "bottom", "left", "block-start", "block-end",
              "inline-start", "inline-end"):
    _SINGLE_KEYWORDS["border-%s-style" % _side] = _SINGLE_KEYWORDS["border-top-style"]
_SINGLE_KEYWORDS["outline-style"] = _SINGLE_KEYWORDS["border-top-style"] | {"auto"}

_COLOR_PROPERTIES = frozenset((
    "color", "background-color", "caret-color", "accent-color", "outline-color",
    "text-decoration-color", "text-emphasis-color", "column-rule-color", "fill",
    "stroke", "flood-color", "lighting-color", "stop-color",
    "-webkit-text-fill-color", "-webkit-text-stroke-color",
))

_OVERFLOW_VALUES = frozenset(("visible", "hidden", "clip", "scroll", "auto", "overlay"))

_LENGTH_PROPERTIES = frozenset((
    "width", "height", "min-width", "min-height", "max-width", "max-height",
    "inline-size", "block-size", "min-inline-size", "min-block-size",
    "max-inline-size", "max-block-size", "margin-top", "margin-right",
    "margin-bottom", "margin-left", "margin-block-start", "margin-block-end",
    "margin-inline-start", "margin-inline-end", "margin-block", "margin-inline",
    "padding-top", "padding-right", "padding-bottom", "padding-left",
    "padding-block-start", "padding-block-end", "padding-inline-start",
    "padding-inline-end", "padding-block", "padding-inline", "top", "right",
    "bottom", "left", "inset-block-start", "inset-block-end", "inset-inline-start",
    "inset-inline-end", "row-gap", "column-gap", "gap", "border-spacing",
    "letter-spacing", "word-spacing", "text-indent", "outline-offset",
))
_SHORTHAND_LENGTH_PROPERTIES = frozenset(("margin", "padding", "inset", "margin-block",
                                          "margin-inline", "padding-block",
                                          "padding-inline", "inset-block", "inset-inline"))

_DISPLAY_KEYWORDS = frozenset((
    "none", "contents", "block", "inline", "inline-block", "flex", "inline-flex",
    "grid", "inline-grid", "flow-root", "table", "inline-table", "table-row-group",
    "table-header-group", "table-footer-group", "table-row", "table-cell",
    "table-column-group", "table-column", "table-caption", "list-item", "ruby",
    "ruby-base", "ruby-text", "ruby-base-container", "ruby-text-container",
    "inline-list-item", "flow", "run-in", "-webkit-box", "-webkit-inline-box",
))
_DISPLAY_OUTSIDE = frozenset(("block", "inline", "run-in"))
_DISPLAY_INSIDE = frozenset(("flow", "flow-root", "table", "flex", "grid", "ruby"))

_LENGTH_TOKEN = re.compile(
    r"^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:px|%|em|rem|ex|ch|cap|ic|lh|rlh|vw|vh|vi|vb|"
    r"vmin|vmax|svw|svh|lvw|lvh|dvw|dvh|cqw|cqh|cqi|cqb|cqmin|cqmax|in|cm|mm|q|pt|pc)?$")
_NUMBER_TOKEN = re.compile(r"^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$")


def _value_tokens(text):
    """Split a value at top-level whitespace, keeping functions and strings whole."""
    tokens, current, depth, quote = [], [], 0, None
    for char in text:
        if quote is not None:
            current.append(char)
            if char == quote:
                quote = None
        elif char in "\"'":
            quote = char
            current.append(char)
        elif char == "(":
            depth += 1
            current.append(char)
        elif char == ")":
            depth -= 1
            if depth < 0:
                return None
            current.append(char)
        elif depth == 0 and char.isspace():
            if current:
                tokens.append("".join(current))
                current = []
        else:
            current.append(char)
    if current:
        tokens.append("".join(current))
    return None if quote is not None or depth != 0 else tokens


def _wrapped_function(token):
    """Whether a token is a var()/env()/attr() substitution or math function."""
    lowered = token.lower()
    if not lowered.endswith(")"):
        return False
    name, paren, _rest = lowered.partition("(")
    return paren == "(" and name in (
        "var", "env", "attr", "calc", "min", "max", "clamp", "fit-content",
        "anchor", "anchor-size")


def _length_token(token, *, auto=False, negative=True):
    lowered = token.lower()
    if lowered in _CSS_WIDE_KEYWORDS:
        return True
    if auto and lowered in ("auto", "none", "normal", "min-content", "max-content",
                            "fit-content", "stretch", "content"):
        return True
    if _wrapped_function(lowered) and lowered.split("(", 1)[0] in (
            "calc", "min", "max", "clamp", "var", "env", "fit-content", "anchor-size"):
        return True
    if not _LENGTH_TOKEN.match(lowered):
        return False
    if not negative and lowered.startswith("-"):
        return False
    if re.fullmatch(r"[+-]?(?:\d+(?:\.\d*)?|\.\d+)", lowered):
        return float(lowered) == 0
    return True


def _valid_display(tokens):
    if not tokens:
        return False
    if len(tokens) == 1:
        return tokens[0] in _DISPLAY_KEYWORDS or _wrapped_function(tokens[0])
    if any(token not in _DISPLAY_OUTSIDE and token not in _DISPLAY_INSIDE
           and token not in ("list-item", "flow-root") and not _wrapped_function(token)
           for token in tokens):
        return False
    outside = [token for token in tokens if token in _DISPLAY_OUTSIDE]
    inside = [token for token in tokens if token in _DISPLAY_INSIDE]
    return len(outside) <= 1 and len(inside) <= 1 and len(tokens) <= 3


def _valid_value(name, value):
    """Whether *value* reads as a declaration for *name* in Blink's parser.

    The property tables cover the values the challenge and ordinary CSS.supports
    calls ask about; a property with no table keeps the permissive presence check.
    """
    value = str(value).strip()
    if not value:
        return False
    if name.startswith("--"):
        return True
    lowered = value.lower()
    if lowered in _CSS_WIDE_KEYWORDS:
        return True
    name = _canonical(name)
    tokens = _value_tokens(value)
    if tokens is None:
        return False
    if name == "display":
        return _valid_display(tokens)
    if name in _SINGLE_KEYWORDS:
        allowed = _SINGLE_KEYWORDS[name]
        return (len(tokens) == 1 and (tokens[0] in allowed or _wrapped_function(tokens[0])))             or (name == "white-space" and lowered in allowed)
    if name in _COLOR_PROPERTIES or (name.startswith("border-") and name.endswith("-color")):
        return len(tokens) == 1 and valid_color(tokens[0])
    if name in ("overflow", "overflow-x", "overflow-y", "overflow-block", "overflow-inline"):
        limit = 2 if name == "overflow" else 1
        return 1 <= len(tokens) <= limit and all(
            token in _OVERFLOW_VALUES or _wrapped_function(token) for token in tokens)
    if name == "text-decoration-line":
        allowed = frozenset(("none", "underline", "overline", "line-through", "blink",
                             "spelling-error", "grammar-error"))
        return len(tokens) >= 1 and all(token in allowed or _wrapped_function(token)
                                        for token in tokens)
    if name == "background-repeat":
        allowed = frozenset(("repeat", "repeat-x", "repeat-y", "no-repeat", "space", "round"))
        return 1 <= len(tokens) <= 2 and all(token in allowed or _wrapped_function(token)
                                             for token in tokens)
    if name in ("width", "height", "min-width", "min-height", "max-width", "max-height",
                "inline-size", "block-size", "min-inline-size", "min-block-size",
                "max-inline-size", "max-block-size"):
        return len(tokens) == 1 and _length_token(tokens[0], auto=True, negative=False)
    if name in ("top", "right", "bottom", "left", "inset-block-start", "inset-block-end",
                "inset-inline-start", "inset-inline-end", "margin-top", "margin-right",
                "margin-bottom", "margin-left", "margin-block-start", "margin-block-end",
                "margin-inline-start", "margin-inline-end"):
        return len(tokens) == 1 and _length_token(tokens[0], auto=True)
    if name in ("padding-top", "padding-right", "padding-bottom", "padding-left",
                "padding-block-start", "padding-block-end", "padding-inline-start",
                "padding-inline-end", "gap", "row-gap", "column-gap"):
        return 1 <= len(tokens) <= (2 if name == "gap" else 1) and all(
            _length_token(token, negative=False) for token in tokens)
    if name in ("margin", "padding", "inset", "margin-block", "margin-inline",
                "padding-block", "padding-inline", "inset-block", "inset-inline"):
        allow_auto = name in ("margin", "inset", "margin-block", "margin-inline",
                              "inset-block", "inset-inline")
        negative = not name.startswith("padding")
        return 1 <= len(tokens) <= (2 if name in ("margin-block", "margin-inline",
                                                  "padding-block", "padding-inline",
                                                  "inset-block", "inset-inline") else 4) \
            and all(_length_token(token, auto=allow_auto, negative=negative)
                    for token in tokens)
    if name in ("border-spacing", "letter-spacing", "word-spacing", "text-indent"):
        return 1 <= len(tokens) <= (2 if name == "border-spacing" else 1) and all(
            _length_token(token, auto=name in ("letter-spacing", "word-spacing"),
                          negative=name != "border-spacing") for token in tokens)
    if name.startswith("border-") and name.endswith("-width"):
        return len(tokens) == 1 and (
            tokens[0] in ("thin", "medium", "thick") or _length_token(tokens[0], negative=False))
    if name == "border-radius":
        return 1 <= len(tokens) <= 4 and all(
            _length_token(token, negative=False) or token == "/" for token in tokens)
    if name in ("opacity", "zoom"):
        return len(tokens) == 1 and (
            bool(_NUMBER_TOKEN.match(tokens[0])) or _length_token(tokens[0], negative=False))
    if name == "z-index":
        return len(tokens) == 1 and (tokens[0] == "auto"
                                     or bool(re.fullmatch(r"[+-]?\d+", tokens[0])))
    if name == "line-height":
        return len(tokens) == 1 and (
            tokens[0] == "normal" or bool(_NUMBER_TOKEN.match(tokens[0]))
            or _length_token(tokens[0], negative=False))
    if name == "font-weight":
        return len(tokens) == 1 and (
            tokens[0] in ("normal", "bold", "bolder", "lighter")
            or bool(re.fullmatch(r"(?:[1-9]\d{0,2}|1000)(?:\.\d+)?", tokens[0])))
    if name == "font-size":
        return len(tokens) == 1 and (
            tokens[0] in ("xx-small", "x-small", "small", "medium", "large", "x-large",
                          "xx-large", "xxx-large", "larger", "smaller")
            or _length_token(tokens[0], negative=False))
    if name == "font-family":
        return bool(value.strip())
    return True


def _consume_declaration(stream):
    stream.skip()
    match = _DECLARATION_NAME.match(stream.text[stream.index:])
    if match is None:
        return False
    name = match.group(0).lower()
    stream.index += match.end()
    stream.skip()
    if stream.peek() != ":":
        return False
    stream.index += 1
    start, depth, quote = stream.index, 0, None
    while stream.index < len(stream.text):
        char = stream.text[stream.index]
        if quote is not None:
            if char == quote:
                quote = None
        elif char in "\"'":
            quote = char
        elif char == "(":
            depth += 1
        elif char == ")":
            if depth == 0:
                break
            depth -= 1
        stream.index += 1
    value = stream.text[start:stream.index].strip()
    return bool(value) and (name.startswith("--") or supported(name)) and _valid_value(name, value)


def _consume_general_enclosed(stream):
    if stream.peek() == "(":
        stream.index += 1
        return stream.take_block() is not None
    saved = stream.index
    if stream.take_function() is None:
        return False
    if stream.take_block() is None:
        stream.index = saved
        return False
    return True


def _supports_condition(text):
    stream = _Stream("(" + str(text) + ")")
    result = _consume_condition(stream)
    if result == _FAILURE:
        return False
    stream.skip()
    if stream.index != len(stream.text):
        return False
    return result == _SUPPORTED


@interface('CSS', None)
class CSS:
    """The CSSOM entry point: one question a page asks before it writes a rule."""

    @staticmethod
    def fn_supports(_realm, property=MISSING, value=MISSING, *_extra):
        """Whether a property is one this tree resolves names for.

        One argument is a whole declaration, as in ``CSS.supports("color: red")``; two
        are a property and a value. Arguments are coerced to strings and anything
        unparseable or unknown answers false rather than throwing, which is what
        Chrome does with a number or a missing argument. A value is only checked for
        being there, because a grammar per property is not modelled.
        """
        if value is MISSING:
            return _supports_condition(_text(property))
        name = _text(property)
        return supported(name) and _valid_value(name, _text(value))


def _text(value):
    if value is MISSING:
        return ""
    return value if isinstance(value, str) else dom_string(value)


