"""Blink's CSSOM serialisation for declaration blocks.

Rule and inline style text read back through ``cssText`` is re-serialised the
way Blink stores it -- hex colours as ``rgb()``/``rgba()`` (named colours stay
words), leading-zero numbers, zero lengths with ``px``, canonical shorthand
orders and selectors with one space between comma-separated alternatives and
around combinators.
"""
from __future__ import annotations

import re

from .colors import NAMED_COLORS


_COLOR_PROPERTIES = frozenset((
    "color", "background", "background-color", "border", "border-color",
    "border-top", "border-right", "border-bottom", "border-left",
    "border-top-color", "border-right-color", "border-bottom-color", "border-left-color",
    "border-block", "border-block-color", "border-block-start", "border-block-end",
    "border-block-start-color", "border-block-end-color", "border-inline",
    "border-inline-color", "border-inline-start", "border-inline-end",
    "border-inline-start-color", "border-inline-end-color",
    "outline", "outline-color", "fill", "stroke", "stop-color", "flood-color",
    "lighting-color", "box-shadow", "text-shadow", "text-decoration-color",
    "column-rule", "column-rule-color", "caret-color", "accent-color",
))

_LENGTH_PROPERTIES = frozenset((
    "margin", "margin-top", "margin-right", "margin-bottom", "margin-left",
    "margin-block", "margin-block-start", "margin-block-end",
    "margin-inline", "margin-inline-start", "margin-inline-end",
    "padding", "padding-top", "padding-right", "padding-bottom", "padding-left",
    "padding-block", "padding-block-start", "padding-block-end",
    "padding-inline", "padding-inline-start", "padding-inline-end",
    "top", "right", "bottom", "left", "inset", "inset-block", "inset-inline",
    "inset-block-start", "inset-block-end", "inset-inline-start", "inset-inline-end",
    "width", "height", "min-width", "min-height", "max-width", "max-height",
    "inline-size", "block-size", "min-inline-size", "min-block-size",
    "max-inline-size", "max-block-size",
    "border-width", "border-top-width", "border-right-width", "border-bottom-width",
    "border-left-width", "border-block-width", "border-block-start-width",
    "border-block-end-width", "border-inline-width", "border-inline-start-width",
    "border-inline-end-width", "border-radius", "border-top-left-radius",
    "border-top-right-radius", "border-bottom-left-radius",
    "border-bottom-right-radius", "border-start-start-radius",
    "border-start-end-radius", "border-end-start-radius", "border-end-end-radius",
    "gap", "row-gap", "column-gap", "border-spacing", "outline-offset",
    "outline-width", "text-indent", "letter-spacing", "word-spacing",
    "transform-origin", "scroll-margin", "scroll-margin-top", "scroll-margin-right",
    "scroll-margin-bottom", "scroll-margin-left", "scroll-padding", "column-rule-width",
))

_TIME_TOKEN = re.compile(r"^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:ms|s)$", re.I)
_NUMBER_TOKEN = re.compile(r"^[+-]?(?:\d+(?:\.\d*)?|\.\d+)$")
_TIMING_WORDS = frozenset(("ease", "linear", "ease-in", "ease-out", "ease-in-out",
                           "step-start", "step-end"))
_TIMING_FUNCTIONS = ("cubic-bezier(", "steps(", "linear(")
_DIRECTIONS = frozenset(("normal", "reverse", "alternate", "alternate-reverse"))
_FILL_MODES = frozenset(("none", "forwards", "backwards", "both"))
_PLAY_STATES = frozenset(("running", "paused"))
_ANIMATION_NONE = "auto ease 0s 1 normal none running none"

_TRANSFORM_FUNCTIONS = {
    "rotate": "angle", "rotatex": "angle", "rotatey": "angle", "rotatez": "angle",
    "skew": "angle", "skewx": "angle", "skewy": "angle",
    "translate": "length", "translatex": "length", "translatey": "length",
    "translatez": "length", "translate3d": "length",
}


def _split_top_level(text, delimiter):
    """Split on *delimiter* outside strings, parentheses and brackets."""
    parts, start, depth, quote, escaped = [], 0, 0, None, False
    for index, char in enumerate(text):
        if quote is not None:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = None
            continue
        if char in ('"', "'"):
            quote = char
        elif char in "([":
            depth += 1
        elif char in ")]":
            depth = max(0, depth - 1)
        elif char == delimiter and depth == 0:
            parts.append(text[start:index])
            start = index + 1
    parts.append(text[start:])
    return parts


def _normalize_numbers(value):
    """``.5`` becomes ``0.5`` everywhere a CSS number appears."""
    out, quote = [], None
    chunks = []
    start = 0
    index = 0
    while index < len(value):
        char = value[index]
        if quote is not None:
            if char == "\\":
                index += 2
                continue
            if char == quote:
                chunks.append((value[start:index + 1], False))
                start = index + 1
                quote = None
        elif char in ('"', "'"):
            chunks.append((value[start:index], True))
            start = index
            quote = char
        index += 1
    chunks.append((value[start:], True))
    for text, plain in chunks:
        if not plain:
            out.append(text)
            continue
        def repl(match):
            sign, digits = match.group(1), match.group(2)
            return f"{sign}0.{digits}"
        out.append(re.sub(r"(?<![\w.])(-?)\.(\d+)", repl, text))
    return "".join(out)


def _hex_to_rgb(token):
    raw = token[1:]
    if len(raw) in (3, 4):
        raw = "".join(char * 2 for char in raw)
    if len(raw) not in (6, 8):
        return token
    red, green, blue = (int(raw[i:i + 2], 16) for i in (0, 2, 4))
    if len(raw) == 8:
        alpha = int(raw[6:8], 16)
        if alpha != 255:
            value = f"{alpha / 255:.4g}"
            return f"rgba({red}, {green}, {blue}, {value})"
    return f"rgb({red}, {green}, {blue})"


def _normalize_colors(value):
    """Turn hex colours in *value* into ``rgb()``/``rgba()``; named colours stay words."""
    return re.sub(r"#[0-9a-fA-F]{3,8}\b", lambda match: _hex_to_rgb(match.group(0)), value)


def _zero_to_px(value):
    """A unitless zero in a length position becomes ``0px``."""
    def repl(match):
        start = match.start()
        before = value[max(0, start - 1):start]
        after = value[match.end():match.end() + 1]
        if before in "#-+" and before not in "+-":
            return match.group(0)
        if before.isdigit() or before == "." or after.isdigit() or after == ".":
            return match.group(0)
        return "0px"
    return re.sub(r"(?<![\w.#%])0(?![\w.%])", repl, value)


_LENGTH_NUMBER = re.compile(
    r"(-?(?:\d+(?:\.\d*)?|\.\d+))(px|em|rem|ex|ch|cap|ic|lh|rlh|vh|vw|vmin|vmax|"
    r"vb|vi|svh|svw|lvh|lvw|dvh|dvw|cqw|cqh|cqi|cqb|cqmin|cqmax|cm|mm|q|in|pt|pc|%)",
    re.I)


def _serialize_length_numbers(value):
    def repl(match):
        number = format(float(match.group(1)), ".6g")
        return number + match.group(2)
    return _LENGTH_NUMBER.sub(repl, value)


def _normalize_lengths(property_name, value, *, zeros=True):
    value = _serialize_length_numbers(_normalize_numbers(value))
    if zeros and property_name in _LENGTH_PROPERTIES:
        value = _zero_to_px(value)
    return value


def _serialize_box_shadow(value):
    layers = []
    for layer in _split_top_level(value, ","):
        tokens = _split_tokens(layer.strip())
        color = None
        inset = False
        lengths = []
        for token in tokens:
            lowered = token.lower()
            if lowered == "inset":
                inset = True
            elif lowered.startswith(("rgb(", "rgba(", "hsl(", "hsla(", "#")) or lowered in NAMED_COLORS or lowered == "transparent":
                color = _normalize_colors(token)
            else:
                lengths.append(_zero_to_px(_normalize_numbers(token)))
        parts = []
        if color is not None:
            parts.append(color)
        parts.extend(lengths)
        if inset:
            parts.append("inset")
        layers.append(" ".join(parts))
    return ", ".join(layers)


def _split_tokens(value):
    """Whitespace tokens, keeping function arguments together."""
    tokens, current, depth, quote = [], [], 0, None
    for char in value:
        if quote is not None:
            current.append(char)
            if char == quote:
                quote = None
            continue
        if char in ('"', "'"):
            quote = char
            current.append(char)
        elif char == "(":
            depth += 1
            current.append(char)
        elif char == ")":
            depth -= 1
            current.append(char)
        elif char.isspace() and depth == 0:
            if current:
                tokens.append("".join(current))
                current = []
        else:
            current.append(char)
    if current:
        tokens.append("".join(current))
    return tokens


def _normalize_transform(value):
    def repl(match):
        name, args = match.group(1), match.group(2)
        kind = _TRANSFORM_FUNCTIONS.get(name.lower())
        parts = [part.strip() for part in args.split(",")]
        fixed = []
        for part in parts:
            part = _normalize_numbers(part)
            if kind == "angle" and _NUMBER_TOKEN.fullmatch(part):
                part = f"{part}deg"
            elif kind == "length" and part == "0":
                part = "0px"
            match = re.fullmatch(r"([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)(.*)", part)
            if match:
                number = format(float(match.group(1)), ".6g")
                part = number + match.group(2)
            fixed.append(part)
        return f"{name}({', '.join(fixed)})"
    return re.sub(r"\b([A-Za-z][A-Za-z0-9]*)\(([^()]*)\)", repl, value)


def _normalize_transform_origin(value):
    tokens = _split_tokens(value.strip())
    tokens = [_zero_to_px(_normalize_numbers(_serialize_length_numbers(token))) for token in tokens]
    if len(tokens) == 1:
        token = tokens[0].lower()
        if token in ("top", "bottom"):
            tokens = ["center", tokens[0]]
        else:
            tokens = [tokens[0], "center"]
    return " ".join(tokens)


def _normalize_animation(value):
    value = _normalize_numbers(value).strip()
    if value.lower() == "none":
        return _ANIMATION_NONE
    tokens = _split_tokens(value)
    duration = timing = delay = iteration = direction = fill = play = name = None
    name = None
    delays = []
    for token in tokens:
        lowered = token.lower()
        if _TIME_TOKEN.fullmatch(token):
            delays.append(token)
        elif lowered == "auto" and duration is None and not delays:
            duration = token
        elif lowered in _TIMING_WORDS or lowered.startswith(_TIMING_FUNCTIONS):
            timing = token
        elif lowered == "infinite":
            iteration = token
        elif _NUMBER_TOKEN.fullmatch(token):
            iteration = token
        elif lowered in _DIRECTIONS:
            direction = token
        elif lowered in _PLAY_STATES:
            play = token
        elif lowered in _FILL_MODES:
            fill = token
        else:
            name = token
    if delays:
        if duration is None:
            duration, delay = delays[0], delays[1] if len(delays) > 1 else None
        else:
            delay = delays[0]
    parts = [
        duration or "0s", timing or "ease", delay or "0s", iteration or "1",
        direction or "normal", fill or "none", play or "running", name or "none",
    ]
    return " ".join(parts)


def _normalize_transition(value):
    layers = []
    for layer in _split_top_level(value, ","):
        tokens = _split_tokens(_normalize_numbers(layer.strip()))
        fixed = []
        for token in tokens:
            if token.lower() == "all" and len(tokens) > 1:
                continue
            fixed.append(token)
        layers.append(" ".join(fixed))
    return ", ".join(layers)


def _normalize_flex_flow(value):
    tokens = _split_tokens(_normalize_numbers(value.strip()))
    return " ".join(token for token in tokens if token.lower() != "nowrap")


def _parse_border_parts(value):
    tokens = _split_tokens(value.strip())
    styles = {"none", "hidden", "dotted", "dashed", "solid", "double",
              "groove", "ridge", "inset", "outset"}
    width = style = color = None
    for token in tokens:
        lowered = token.lower()
        if lowered in styles:
            style = token
        elif re.fullmatch(r"(?:thin|medium|thick|0|(?:\d+(?:\.\d*)?|\.\d+)(?:px|em|rem|pt|pc|in|cm|mm|q))", lowered):
            width = token
        elif lowered in NAMED_COLORS or lowered.startswith(("rgb(", "rgba(", "hsl(", "hsla(", "#")) or lowered == "currentcolor":
            color = token
    return width, style, color


def _expand_border_override(declarations):
    """Expand a border shorthand that a later border-* declaration overrides."""
    names = [name for name, _value, _priority in declarations]
    if "border" not in names:
        return None
    border_index = names.index("border")
    later = [name for name in names[border_index + 1:]
             if name.startswith("border-") and not name.startswith(("border-radius", "border-spacing",
                                                                    "border-collapse", "border-image"))]
    if not later:
        return None
    width, style, color = _parse_border_parts(declarations[border_index][1])
    widths = [width or "medium"] * 4
    styles = [style or "none"] * 4
    colors = [color or "currentcolor"] * 4
    removed = set()
    for index in range(border_index + 1, len(declarations)):
        name, value, _priority = declarations[index]
        if name == "border-width":
            parts = _split_tokens(value)
            if len(parts) == 1:
                parts = parts * 4
            elif len(parts) == 2:
                parts = [parts[0], parts[1], parts[0], parts[1]]
            elif len(parts) == 3:
                parts = [parts[0], parts[1], parts[2], parts[1]]
            widths = parts[:4]
            removed.add(index)
        elif name == "border-style":
            parts = _split_tokens(value)
            if len(parts) == 1:
                parts = parts * 4
            elif len(parts) == 2:
                parts = [parts[0], parts[1], parts[0], parts[1]]
            elif len(parts) == 3:
                parts = [parts[0], parts[1], parts[2], parts[1]]
            styles = parts[:4]
            removed.add(index)
        elif name == "border-color":
            parts = _split_tokens(value)
            if len(parts) == 1:
                parts = parts * 4
            elif len(parts) == 2:
                parts = [parts[0], parts[1], parts[0], parts[1]]
            elif len(parts) == 3:
                parts = [parts[0], parts[1], parts[2], parts[1]]
            colors = parts[:4]
            removed.add(index)
    def collapse(values):
        top, right, bottom, left = values
        if top == right == bottom == left:
            return top
        if top == bottom and right == left:
            return f"{top} {right}"
        if right == left:
            return f"{top} {right} {bottom}"
        return f"{top} {right} {bottom} {left}"

    width_text = collapse(widths)
    style_text = collapse(styles)
    # Chrome serialises the four border parts in the order the override left them.
    replacement = [
        ("border-style", style_text, ""),
        ("border-color", " ".join(_split_color_values(collapse(colors))), ""),
        ("border-image", "none", ""),
        ("border-width", " ".join(_split_tokens(_zero_to_px(_normalize_numbers(width_text)))), ""),
    ]
    result = []
    for index, declaration in enumerate(declarations):
        if index in removed:
            continue
        if index == border_index:
            result.extend(replacement)
        else:
            result.append(declaration)
    return result


def _split_color_values(value):
    return [_normalize_colors(part) for part in _split_tokens(value)]


def _normalize_declaration(name, value):
    if name in _COLOR_PROPERTIES:
        value = _normalize_colors(_normalize_numbers(value))
    if name == "box-shadow":
        return _serialize_box_shadow(value)
    if name == "animation":
        return _normalize_animation(value)
    if name in ("transition", "transition-property"):
        return _normalize_transition(value) if name == "transition" else _normalize_numbers(value)
    if name == "flex-flow":
        return _normalize_flex_flow(value)
    if name == "transform":
        return _normalize_transform(_normalize_numbers(value))
    if name == "transform-origin":
        return _normalize_transform_origin(value)
    if name in ("grid-area", "grid-column", "grid-row"):
        return re.sub(r"\s*/\s*", " / ", _normalize_numbers(value))
    if name == "stroke-dasharray":
        return re.sub(r"\s*,\s*", ", ", _normalize_numbers(value))
    if name in _LENGTH_PROPERTIES:
        return _normalize_lengths(name, value)
    if name in ("outline", "border", "background"):
        value = _normalize_colors(_normalize_numbers(value))
        tokens = _split_tokens(value)
        return " ".join(_zero_to_px(token) if token == "0" else token for token in tokens)
    if name == "font-family":
        return ", ".join(part.strip() for part in _split_top_level(value, ","))
    if name in ("font", "line-height"):
        return _normalize_numbers(value)
    return _normalize_numbers(value)


def serialize_computed_transform(value):
    if not isinstance(value, str) or not value.strip():
        return value
    return _normalize_transform(value)


def serialize_declarations(declarations):
    """Blink's serialised declaration block body (without the enclosing braces)."""
    declarations = list(declarations)
    expanded = _expand_border_override(declarations)
    if expanded is not None:
        declarations = expanded
    chunks = []
    for name, value, priority in declarations:
        normalized = _normalize_declaration(name, value)
        chunks.append(f"{name}: {normalized}{' !important' if priority else ''};")
    return " ".join(chunks)


def _normalize_selector_commas(selector):
    parts = _split_top_level(selector, ",")
    return ", ".join(part.strip() for part in parts)


def serialize_selector(selector):
    """One selector list with Blink's comma and combinator spacing."""
    selector = _normalize_selector_commas(selector.strip())
    out = []
    depth = 0
    quote = None
    escaped = False
    for index, char in enumerate(selector):
        if quote is not None:
            out.append(char)
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = None
            continue
        if char in ('"', "'"):
            quote = char
            out.append(char)
            continue
        if char in "([":
            depth += 1
            out.append(char)
            continue
        if char in ")]":
            depth = max(0, depth - 1)
            out.append(char)
            continue
        if depth == 0 and char in ">+~":
            while out and out[-1] == " ":
                out.pop()
            if out:
                out.append(" ")
            out.append(char)
            next_char = selector[index + 1] if index + 1 < len(selector) else ""
            if next_char and next_char != " ":
                out.append(" ")
            continue
        out.append(char)
    return "".join(out).strip()
