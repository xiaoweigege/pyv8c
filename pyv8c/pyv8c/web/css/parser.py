"""CSS declaration parsing and serialization."""
import re
from ...foundation.arguments import dom_string
from .colors import NAMED_COLORS, SYSTEM_COLORS
from .serialization import serialize_declarations
from .all_properties import ALL_EXPANSION_NAMES, ALL_INSET_SIDES
from .values import _ABSOLUTE_LENGTH, _ABSOLUTE_LENGTH_PROPERTIES, absolute_length_px, length_math

_NAME_RE = re.compile(r"^(?:--[A-Za-z0-9_-]+|-?[A-Za-z_][A-Za-z0-9_-]*)$")


#: Vendor-prefixed properties Blink parses as their unprefixed alias.
_ALIASES = {
    "-webkit-transform": "transform",
    "-webkit-transform-origin": "transform-origin",
    "-webkit-transform-style": "transform-style",
    "-webkit-border-radius": "border-radius",
    "-webkit-border-top-left-radius": "border-top-left-radius",
    "-webkit-border-top-right-radius": "border-top-right-radius",
    "-webkit-border-bottom-left-radius": "border-bottom-left-radius",
    "-webkit-border-bottom-right-radius": "border-bottom-right-radius",
    "-webkit-perspective": "perspective",
    "-webkit-perspective-origin": "perspective-origin",
    "-webkit-margin-before": "margin-block-start",
    "-webkit-margin-after": "margin-block-end",
    "-webkit-margin-start": "margin-inline-start",
    "-webkit-margin-end": "margin-inline-end",
    "-webkit-padding-before": "padding-block-start",
    "-webkit-padding-after": "padding-block-end",
    "-webkit-padding-start": "padding-inline-start",
    "-webkit-padding-end": "padding-inline-end",
    "-webkit-logical-width": "inline-size",
    "-webkit-logical-height": "block-size",
    "-webkit-min-logical-width": "min-inline-size",
    "-webkit-min-logical-height": "min-block-size",
    "-webkit-max-logical-width": "max-inline-size",
    "-webkit-max-logical-height": "max-block-size",
}

for _legacy, _logical in (("before", "block-start"), ("after", "block-end"),
                          ("start", "inline-start"), ("end", "inline-end")):
    for _suffix in ("", "-color", "-style", "-width"):
        _ALIASES[f"-webkit-border-{_legacy}{_suffix}"] = f"border-{_logical}{_suffix}"

def _property_name(value):
    value = str(dom_string(value)).strip()
    if value.startswith("--"):
        return value if _NAME_RE.match(value) else ""
    value = value.lower()
    value = _ALIASES.get(value, value)
    return value if _NAME_RE.match(value) else ""


def _normalize_value(value):
    value = str(dom_string(value)).strip()
    if not value or '\x00' in value or any(True for _ in _top_level_delimiters(value, '{};')):
        return ""
    return re.sub(r"[ \t\r\n]+", " ", value)


def _canonical_absolute_length(name, value):
    if name not in _ABSOLUTE_LENGTH_PROPERTIES:
        return value
    if value.lower().startswith('calc(') and '%' not in value:
        pixels = length_math(value)
        if pixels is not None:
            return f'calc({pixels:.6g}px)'
    match = _ABSOLUTE_LENGTH.fullmatch(value)
    if match is None:
        return value
    amount = format(float(match[1]), '.15g')
    return f'{amount}{match[2].lower()}'


_BOX_SIDES = ('top', 'right', 'bottom', 'left')


def _space_parts(value):
    """Split a CSS value on top-level whitespace, or None when unbalanced."""
    parts, current, depth, quote = [], [], 0, None
    for char in value:
        if quote:
            current.append(char)
            if char == quote:
                quote = None
        elif char in ('"', "'"):
            quote = char
            current.append(char)
        elif char == '(':
            depth += 1
            current.append(char)
        elif char == ')':
            depth -= 1
            current.append(char)
        elif char.isspace() and depth == 0:
            if current:
                parts.append(''.join(current))
                current = []
        else:
            current.append(char)
    if current:
        parts.append(''.join(current))
    if depth != 0 or quote:
        return None
    return parts


def _box_quad(top, right, bottom, left):
    """Collapse four box values to Chrome's shortest serialization."""
    if left == right:
        if bottom == top:
            return top if right == top else f'{top} {right}'
        return f'{top} {right} {bottom}'
    return f'{top} {right} {bottom} {left}'


def _box_values(value):
    """The four values represented by a simple margin/padding shorthand."""
    parts = _space_parts(value)
    if parts is None or not 1 <= len(parts) <= 4:
        return None
    return (parts[0], parts[1] if len(parts) > 1 else parts[0],
            parts[2] if len(parts) > 2 else parts[0],
            parts[3] if len(parts) > 3 else parts[1] if len(parts) > 1 else parts[0])


_CSS_WIDE_KEYWORDS = frozenset(('initial', 'inherit', 'unset', 'revert', 'revert-layer'))
_BORDER_RADIUS_CORNERS = ('border-top-left-radius', 'border-top-right-radius',
                          'border-bottom-right-radius', 'border-bottom-left-radius')
_BORDER_STYLES = frozenset(('none', 'hidden', 'dotted', 'dashed', 'solid', 'double',
                            'groove', 'ridge', 'inset', 'outset'))
_BORDER_WIDTH_KEYWORDS = frozenset(('thin', 'medium', 'thick'))
_BORDER_WIDTH_RE = re.compile(
    r'^(?:calc|min|max|clamp|var)\(|[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:px|em|rem|ex|ch|vw|vh|vmin|vmax|cm|mm|in|pt|pc|q)?$',
    re.I)
_BORDER_IMAGE_DEFAULTS = (
    ('border-image-source', 'none'), ('border-image-slice', '100%'),
    ('border-image-width', '1'), ('border-image-outset', '0'),
    ('border-image-repeat', 'stretch'),
)
BORDER_IMAGE_NAMES = tuple(name for name, _ in _BORDER_IMAGE_DEFAULTS)
BORDER_LONGHAND_NAMES = frozenset(
    [f'border-{side}-{kind}' for kind in ('width', 'style', 'color') for side in _BOX_SIDES]
    + list(BORDER_IMAGE_NAMES))


def _split_top_level_slash(value):
    positions = list(_top_level_delimiters(value, '/'))
    if len(positions) > 1:
        return None
    if not positions:
        return value, None
    position = positions[0]
    return value[:position].strip(), value[position + 1:].strip()


def _radius_token(token):
    if token.lower() in _CSS_WIDE_KEYWORDS:
        return token.lower()
    if re.fullmatch(r'[+-]?(?:\d+(?:\.\d*)?|\.\d+)', token):
        return '0px' if float(token) == 0 else token
    if token.lower().endswith('px'):
        match = _ABSOLUTE_LENGTH.fullmatch(token)
        return f"{format(float(match[1]), '.15g')}px" if match else token
    pixels = absolute_length_px(token)
    if pixels is not None:
        return f"{format(pixels, '.15g')}px"
    return token


def parse_border_radius_shorthand(value):
    """Expand ``border-radius: h [/ v]`` into its four physical corners."""
    text = str(value).strip()
    if not text:
        return None
    if text.lower() in _CSS_WIDE_KEYWORDS:
        return [(name, text.lower()) for name in _BORDER_RADIUS_CORNERS]
    split = _split_top_level_slash(text)
    if split is None:
        return None
    horizontal, vertical = split
    top = _box_values(horizontal)
    if top is None:
        return None
    bottom = _box_values(vertical) if vertical is not None else top
    if bottom is None:
        return None
    horizontal_parts = tuple(_radius_token(part) for part in top)
    vertical_parts = tuple(_radius_token(part) for part in bottom)
    return [(corner, horizontal_part if horizontal_part == vertical_part
             else f'{horizontal_part} {vertical_part}')
            for corner, horizontal_part, vertical_part in
            zip(_BORDER_RADIUS_CORNERS, horizontal_parts, vertical_parts)]


def serialize_border_radius_corners(corners):
    """Blink's shortest ``border-radius`` serialization of four corner values."""
    horizontal, vertical = [], []
    for corner in corners:
        parts = _space_parts(str(corner)) or [str(corner)]
        horizontal.append(parts[0])
        vertical.append(parts[1] if len(parts) > 1 else parts[0])
    h = _box_quad(*horizontal)
    v = _box_quad(*vertical)
    return h if h == v else f'{h} / {v}'


OUTLINE_LONGHAND_NAMES = ('outline-width', 'outline-style', 'outline-color')


def parse_outline_shorthand(value):
    """Expand ``outline: ...`` into its three longhands, or None when unparseable."""
    lowered = value.strip().lower()
    if lowered in _CSS_WIDE_KEYWORDS:
        return [(name, lowered) for name in OUTLINE_LONGHAND_NAMES]
    parts = _space_parts(value)
    if not parts or len(parts) > 3:
        return None
    width = style = color = None
    for part in parts:
        low = part.lower()
        if (low in _BORDER_STYLES or low == 'auto') and style is None:
            style = low
        elif (low in _BORDER_WIDTH_KEYWORDS or _BORDER_WIDTH_RE.match(part)) and width is None:
            width = part
        elif valid_color(part) and color is None:
            color = part
        else:
            return None
    return [('outline-width', width or 'medium'), ('outline-style', style or 'none'),
            ('outline-color', color or 'currentcolor')]


def parse_border_shorthand(value):
    """Expand ``border: ...`` into its 17 longhands, or None when unparseable."""
    lowered = value.strip().lower()
    if lowered in _CSS_WIDE_KEYWORDS:
        names = [f'border-{side}-{kind}' for kind in ('width', 'style', 'color')
                 for side in _BOX_SIDES] + list(BORDER_IMAGE_NAMES)
        return [(name, lowered) for name in names]
    parts = _space_parts(value)
    if not parts or len(parts) > 3:
        return None
    width = style = color = None
    for part in parts:
        low = part.lower()
        if low in _BORDER_STYLES and style is None:
            style = low
        elif (low in _BORDER_WIDTH_KEYWORDS or _BORDER_WIDTH_RE.match(part)) and width is None:
            width = part
        elif valid_color(part) and color is None:
            color = part
        else:
            return None
    width, style, color = width or 'medium', style or 'none', color or 'currentcolor'
    expanded = []
    for kind, component in (('width', width), ('style', style), ('color', color)):
        for side in _BOX_SIDES:
            expanded.append((f'border-{side}-{kind}', component))
    expanded.extend(_BORDER_IMAGE_DEFAULTS)
    return expanded


def _expand_box_conflicts(declarations, force=None):
    """Expand box shorthands when they overlap longhands, preserving cascade priority."""
    result = []
    names = {name for name, _, _ in declarations}
    for name, value, priority in declarations:
        parts = _box_values(value) if name in ('margin', 'padding') else None
        overlap = parts is not None and (force == name or any(
            name + '-' + side in names for side in _BOX_SIDES))
        items = [(name + '-' + side, part, priority)
                 for side, part in zip(_BOX_SIDES, parts)] if overlap else [(name, value, priority)]
        for item in items:
            previous = next((i for i, old in enumerate(result) if old[0] == item[0]), None)
            if previous is None:
                result.append(item)
            elif result[previous][2] != 'important' or item[2] == 'important':
                if overlap:
                    result.pop(previous)
                    result.append(item)
                else:
                    result[previous] = item
    return result


def _serialize_border_block(values, priority):
    """Serialize the 17 border longhands the way Chrome's cssText groups them."""
    widths = [values[f'border-{side}-width'] for side in _BOX_SIDES]
    styles = [values[f'border-{side}-style'] for side in _BOX_SIDES]
    colors = [values[f'border-{side}-color'] for side in _BOX_SIDES]
    image = [values[name] for name in BORDER_IMAGE_NAMES]
    every = widths + styles + colors + image
    if all(value.lower() in _CSS_WIDE_KEYWORDS for value in every) and len(
            {value.lower() for value in every}) == 1:
        return [('border', widths[0], priority)]
    if len(set(widths)) == len(set(styles)) == len(set(colors)) == 1:
        if image == [value for _, value in _BORDER_IMAGE_DEFAULTS]:
            parts = []
            if widths[0].lower() != 'medium':
                parts.append(widths[0])
            if styles[0].lower() != 'none':
                parts.append(styles[0])
            if colors[0].lower() != 'currentcolor':
                parts.append(colors[0])
            if parts:
                return [('border', ' '.join(parts), priority)]
    image_text = ('none' if image == [value for _, value in _BORDER_IMAGE_DEFAULTS]
                  else ' '.join(image))
    return [
        ('border-width', _box_quad(*widths), priority),
        ('border-style', _box_quad(*styles), priority),
        ('border-color', _box_quad(*colors), priority),
        ('border-image', image_text, priority),
    ]


def _expand_all(declarations):
    """The longhand list Blink serialises when ``all`` sits beside other declarations."""
    _, keyword, priority = declarations[0]
    later = {}
    order = []
    for name, value, declaration_priority in declarations[1:]:
        if name in later:
            order.remove(name)
        later[name] = (name, value, declaration_priority)
        order.append(name)
    if not any(not name.startswith('--') for name in order):
        return None
    inset_overridden = 'inset' in later or any(name in later for name in ALL_INSET_SIDES)
    expanded = []
    for name in ALL_EXPANSION_NAMES:
        if inset_overridden:
            for side, anchor in ALL_INSET_SIDES.items():
                if anchor == name and side != 'bottom' and side not in later and 'inset' not in later:
                    expanded.append((side, keyword, priority))
        if name == 'inset':
            if not inset_overridden:
                if name not in later:
                    expanded.append((name, keyword, priority))
            elif 'bottom' not in later and 'inset' not in later:
                expanded.append(('bottom', keyword, priority))
            continue
        if name in later:
            continue
        expanded.append((name, keyword, priority))
    return expanded, [later[name] for name in order]


def _group_overflow_declarations(declarations):
    """Blink serializes an inline overflow-x/overflow-y pair as overflow."""
    if any(name == 'overflow' for name, _, _ in declarations):
        return declarations
    xs = [item for item in declarations if item[0] == 'overflow-x']
    ys = [item for item in declarations if item[0] == 'overflow-y']
    if not xs or not ys:
        return declarations
    x_item, y_item = xs[-1], ys[-1]
    priority = x_item[2]
    if y_item[2] != priority:
        return declarations
    text = x_item[1] if x_item[1] == y_item[1] else f'{x_item[1]} {y_item[1]}'
    first = min(declarations.index(x_item), declarations.index(y_item))
    grouped = []
    for index, item in enumerate(declarations):
        if index == first:
            grouped.append(('overflow', text, priority))
        elif item[0] in ('overflow-x', 'overflow-y'):
            continue
        else:
            grouped.append(item)
    return grouped


def _serialize_declarations(declarations):
    if declarations and declarations[0][0] == 'all':
        expanded = _expand_all(declarations)
        if expanded is not None:
            # Blink prints the all-expanded keywords raw; its shorthand
            # normalisers would otherwise rewrite ``border: initial``.
            prefix, later = expanded
            head = " ".join(f"{name}: {value}{' !important' if priority else ''};"
                            for name, value, priority in prefix)
            tail = serialize_declarations(later)
            return f"{head} {tail}" if tail else head
    declarations = _group_overflow_declarations(declarations)
    grouped = []
    emitted_border = set()
    index, count = 0, len(declarations)
    while index < count:
        name, value, priority = declarations[index]
        if name in BORDER_LONGHAND_NAMES:
            if priority in emitted_border:
                index += 1
                continue
            values = {}
            for n, v, p in declarations:
                if n in BORDER_LONGHAND_NAMES and p == priority and n not in values:
                    values[n] = v
            if len(values) == len(BORDER_LONGHAND_NAMES):
                grouped.extend(_serialize_border_block(values, priority))
                emitted_border.add(priority)
                index += 1
                continue
        radius_group = declarations[index:index + 4]
        if (len(radius_group) == 4 and [item[0] for item in radius_group] ==
                list(_BORDER_RADIUS_CORNERS) and len({item[2] for item in radius_group}) == 1):
            grouped.append(('border-radius',
                            serialize_border_radius_corners([item[1] for item in radius_group]),
                            radius_group[0][2]))
            index += 4
            continue
        for shorthand in ('margin', 'padding'):
            group = declarations[index:index + 4]
            if (len(group) == 4 and [item[0] for item in group] ==
                    [shorthand + '-' + side for side in _BOX_SIDES]
                    and len({item[2] for item in group}) == 1):
                top, right, bottom, left = (item[1] for item in group)
                grouped.append((shorthand, _box_quad(top, right, bottom, left), group[0][2]))
                index += 4
                break
        else:
            grouped.append(declarations[index])
            index += 1
    return serialize_declarations(grouped)


def _valid_width(value):
    """Reject unsupported bare width identifiers at CSSOM parse time."""
    lower = value.lower()
    if lower in ('auto', 'min-content', 'max-content', 'fit-content', 'stretch',
                 'inherit', 'initial', 'unset', 'revert', 'revert-layer'):
        return True
    if lower.startswith(('calc(', 'min(', 'max(', 'clamp(', 'var(', 'fit-content(')):
        return True
    match = re.fullmatch(r'([+-]?(?:\d+(?:\.\d*)?|\.\d+))'
                         r'(px|%|em|rem|vw|vh|vmin|vmax|in|cm|mm|q|pt|pc|ch|ex)?', lower)
    return match is not None and float(match[1]) >= 0 and (match[2] is not None or float(match[1]) == 0)


_FONT_SINGLE_KEYWORDS = frozenset({
    'caption', 'icon', 'menu', 'message-box', 'small-caption', 'status-bar',
    'inherit', 'initial', 'unset', 'revert', 'revert-layer',
})


def _valid_font(value):
    # A lone identifier cannot be a font shorthand unless it names a system font
    # or a CSS-wide keyword. In particular, Safari's -apple-system-body is not
    # accepted by Chrome's CSS parser.
    return (not re.fullmatch(r'[-a-zA-Z]+', value)
            or value.lower() in _FONT_SINGLE_KEYWORDS)



def _split_priority(value):
    match = re.search(r"\s*!\s*important\s*$", value, re.I)
    return (value[:match.start()].rstrip(), "important") if match else (value, "")

def _top_level_important(value):
    """Whether a CSS value contains ``!important`` outside strings and functions.

    ``CSSStyleDeclaration`` property setters and ``setProperty`` reject such a
    value: the priority is a separate argument there, which is why Chrome ignores
    ``style.fontSize = "150px !important"`` while ``cssText`` accepts it.
    """
    quote, depth, escaped, index = None, 0, False, 0
    while index < len(value):
        char = value[index]
        if quote is not None:
            if escaped:
                escaped = False
            elif char == '\\':
                escaped = True
            elif char == quote:
                quote = None
        elif char in ('"', "'"):
            quote = char
        elif char == '(':
            depth += 1
        elif char == ')':
            depth = max(0, depth - 1)
        elif char == '!' and depth == 0 and re.match(r"!\s*important(?:\s|$)", value[index:], re.I):
            return True
        index += 1
    return False


#: Blink accepts its focus-ring color keyword anywhere a color is taken.
FOCUS_RING_COLOR = '-webkit-focus-ring-color'

def valid_color(value):
    """Recognize color keywords, hexadecimal colors and CSS color functions."""
    value = str(value).strip().lower()
    if value in NAMED_COLORS or value in SYSTEM_COLORS or value in (
            FOCUS_RING_COLOR, 'currentcolor', 'inherit', 'initial', 'unset',
            'revert', 'revert-layer'):
        return True
    if re.fullmatch(r'#(?:[0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})', value):
        return True
    return bool(re.fullmatch(r'(?:rgb|rgba|hsl|hsla|hwb|lab|lch|oklab|oklch|color|'
                             r'color-mix|light-dark|device-cmyk|var)\(.+\)', value, re.S))


#: Longhands that take a single color, so a value outside that grammar is dropped.
_SINGLE_COLOR_PROPERTIES = frozenset((
    'color', 'background-color', 'outline-color', 'caret-color', 'accent-color',
    'column-rule-color', 'text-decoration-color', 'text-emphasis-color',
    'flood-color', 'lighting-color', 'stop-color', '-webkit-text-fill-color',
    '-webkit-text-stroke-color', '-webkit-tap-highlight-color',
))

#: Values each color property accepts besides a color.
_COLOR_EXTRA_KEYWORDS = {
    'outline-color': frozenset(('auto',)),
    'caret-color': frozenset(('auto',)),
    'accent-color': frozenset(('auto',)),
    'column-rule-color': frozenset(('currentcolor',)),
}

def _color_declaration(name, value):
    """Validate a color-property value and lowercase the keywords Chrome serializes."""
    if not value:
        return value
    if not (name in _SINGLE_COLOR_PROPERTIES
            or (name.startswith('border-') and name.endswith('-color'))):
        return value
    stripped = str(value).strip()
    lowered = stripped.lower()
    if lowered in ('currentcolor', 'inherit', 'initial', 'unset', 'revert', 'revert-layer'):
        return lowered
    if lowered in _COLOR_EXTRA_KEYWORDS.get(name, ()):
        return lowered
    if not valid_color(stripped):
        return None
    if lowered in NAMED_COLORS or lowered in SYSTEM_COLORS or lowered == FOCUS_RING_COLOR:
        return lowered
    return value


def strip_comments(text):
    """Remove CSS comments outside strings, leaving a space where one stood."""
    out, index, length = [], 0, len(text)
    quote = None
    escaped = False
    while index < length:
        char = text[index]
        if quote is not None:
            out.append(char)
            if escaped:
                escaped = False
            elif char == '\\':
                escaped = True
            elif char == quote:
                quote = None
            index += 1
            continue
        if escaped:
            escaped = False
            out.append(char)
        elif char == '\\':
            escaped = True
            out.append(char)
        elif char in ('"', "'"):
            quote = char
            out.append(char)
        elif text.startswith('/*', index):
            end = text.find('*/', index + 2)
            out.append(' ')
            if end < 0:
                break
            index = end + 2
            continue
        else:
            out.append(char)
        index += 1
    return ''.join(out)


def parse_declarations(raw):
    """Parse ``a: b; c: d !important`` into a declaration list.

    A repeated property keeps the position of its first occurrence and the value
    of its last; this is the single parser for ``cssText`` and the cascade reader.
    """
    declarations, positions = [], {}
    raw, start = strip_comments(str(raw)), 0
    for end in (*_top_level_delimiters(raw, ';'), len(raw)):
        chunk, start = raw[start:end], end + 1
        if ":" not in chunk:
            continue
        name, value = chunk.split(":", 1)
        name = _property_name(name)
        if not name:
            continue
        value, priority = _split_priority(_normalize_value(value))
        if not value:
            continue
        if (name == 'width' and not _valid_width(value)
                or name == 'font' and not _valid_font(value)):
            continue
        value = _color_declaration(name, value)
        if value is None:
            continue
        value = _canonical_absolute_length(name, value)
        if name == 'all':
            lowered = value.lower()
            if lowered not in _CSS_WIDE_KEYWORDS:
                continue
            declarations = [('all', lowered, priority)]
            positions = {'all': 0}
            continue
        if name == 'border':
            expanded = parse_border_shorthand(value)
            if expanded is not None:
                declarations = [entry for entry in declarations
                                if entry[0] != 'border' and entry[0] not in BORDER_LONGHAND_NAMES]
                declarations.extend((longhand, component, priority)
                                    for longhand, component in expanded)
                positions = {n: index for index, (n, _, _) in enumerate(declarations)}
                continue
        item = (name, value, priority)
        if name in positions:
            old = declarations[positions[name]]
            if old[2] == 'important' and priority != 'important':
                continue
            declarations.pop(positions[name])
            declarations.append(item)
            positions = {name: index for index, (name, _, _) in enumerate(declarations)}
        else:
            positions[name] = len(declarations)
            declarations.append(item)
        declarations = _expand_box_conflicts(declarations)
        positions = {name: index for index, (name, _, _) in enumerate(declarations)}
    declarations = _expand_box_conflicts(declarations)
    # Blink serialises normal declarations before !important ones, each group
    # keeping its source order.
    return ([item for item in declarations if item[2] != 'important']
            + [item for item in declarations if item[2] == 'important'])



def _top_level_delimiters(text, delimiters):
    """CSS separators outside strings, escapes, comments and functions."""
    quote, depth, escaped, comment = None, 0, False, False
    index = 0
    while index < len(text):
        char = text[index]
        if comment:
            if text[index:index+2] == '*/':
                comment = False
                index += 1
        elif escaped:
            escaped = False
        elif char == '\\':
            escaped = True
        elif quote:
            if char == quote:
                quote = None
        elif char in ('"', "'"):
            quote = char
        elif text[index:index+2] == '/*':
            comment = True
            index += 1
        elif char in '([':
            depth += 1
        elif char in ')]':
            depth = max(0, depth - 1)
        elif not depth and char in delimiters:
            yield index
        index += 1



