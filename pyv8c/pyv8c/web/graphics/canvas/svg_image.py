"""Rasterize the simple SVG images pages draw through canvas.

Only flat coloured ``<rect>`` shapes with tag or inline style rules are covered;
that is enough for the CSS media-query colour probes and icon-sized data URLs
that reach ``drawImage``.  Media queries evaluate against the light system
prefers-color-scheme Chrome reports.
"""
import re

_HEX = re.compile(r'#([0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$')
_FUNCTION = re.compile(r'(rgba?)\(([^()]*)\)$', re.I)
_LENGTH = re.compile(r'^\s*([0-9.]+)(px)?\s*$')


def _length(value, fallback=0.0):
    match = _LENGTH.match(str(value or ''))
    return float(match[1]) if match else fallback


def _attributes(tag):
    attributes = {}
    for match in re.finditer(r'([a-zA-Z_:][-a-zA-Z0-9_:.]*)\s*=\s*(["\'])(.*?)\2', tag, re.S):
        attributes[match[1]] = match[3]
    return attributes


def _color(text):
    value = str(text or '').strip().lower()
    if not value or value in ('none', 'transparent'):
        return None
    match = _HEX.match(value)
    if match:
        digits = match[1]
        if len(digits) in (3, 4):
            digits = ''.join(character * 2 for character in digits)
        red, green, blue = (int(digits[index:index + 2], 16) for index in (0, 2, 4))
        alpha = int(digits[6:8], 16) if len(digits) == 8 else 255
        return red, green, blue, alpha
    match = _FUNCTION.match(value)
    if match:
        parts = [part for part in re.split(r'[\s,/]+', match[2].strip()) if part]
        if len(parts) >= 3:
            try:
                channels = [max(0, min(255, round(float(part.rstrip('%')) *
                                                    (2.55 if part.endswith('%') else 1))))
                            for part in parts[:3]]
                alpha = 255
                if len(parts) > 3:
                    fourth = parts[3]
                    alpha = max(0, min(255, round(float(fourth.rstrip('%')) *
                                                  (1 if fourth.endswith('%') else 255) / 100
                                                  if fourth.endswith('%') else float(fourth) * 255)))
                return channels[0], channels[1], channels[2], alpha
            except ValueError:
                return None
    from ...css.colors import NAMED_COLORS, SYSTEM_COLORS
    if value in SYSTEM_COLORS:
        match = _FUNCTION.match(SYSTEM_COLORS[value])
        if match:
            return _color(SYSTEM_COLORS[value])
    packed = NAMED_COLORS.get(value)
    if packed is not None:
        return (packed >> 16) & 255, (packed >> 8) & 255, packed & 255, (packed >> 24) & 255
    return None


def _declarations(text):
    result = {}
    for chunk in str(text or '').split(';'):
        name, separator, value = chunk.partition(':')
        if separator:
            result[name.strip().lower()] = value.strip()
    return result


def _style_rules(css, dark):
    """``rect -> declarations`` from the sheet, dropping non-matching media blocks."""
    rules = {}
    css = re.sub(r'/\*.*?\*/', '', css or '', flags=re.S)
    index = 0
    while index < len(css):
        at = css.find('@media', index)
        brace = css.find('{', index)
        if brace == -1:
            break
        if at != -1 and at < brace:
            header_end = css.find('{', at)
            if header_end == -1:
                break
            header = css[header_end + 1:brace]
            condition = css[at:header_end].lower()
            depth, cursor = 1, header_end + 1
            while cursor < len(css) and depth:
                depth += (css[cursor] == '{') - (css[cursor] == '}')
                cursor += 1
            block = css[header_end + 1:cursor - 1]
            applies = True
            if 'prefers-color-scheme' in condition:
                wants_dark = 'dark' in condition
                wants_light = 'light' in condition
                applies = (dark and wants_dark) or (not dark and wants_light)
            if applies:
                for selector, declarations in _style_rules(block, dark).items():
                    rules.setdefault(selector, {}).update(declarations)
            index = cursor
            continue
        selector_text = css[index:brace].strip()
        close = css.find('}', brace)
        if close == -1:
            break
        declarations = _declarations(css[brace + 1:close])
        for selector in selector_text.split(','):
            rules.setdefault(selector.strip().lower(), {}).update(declarations)
        index = close + 1
    return rules


def _rule_fill(rules, attributes):
    fill = None
    classes = {'.' + name for name in str(attributes.get('class', '')).split()}
    ident = attributes.get('id')
    for selector in ('rect', '*', *classes, ('#' + ident) if ident else None):
        if selector and selector in rules and 'fill' in rules[selector]:
            fill = rules[selector]['fill']
    return fill


def rasterize_svg(data, dark=False):
    """RGBA pixels and size for a simple SVG image, or ``None`` when unsupported."""
    text = data.decode('utf-8', 'replace')
    root = re.search(r'<svg\b[^>]*>', text, re.I)
    if root is None:
        return None
    root_attrs = _attributes(root.group(0))
    width = int(round(_length(root_attrs.get('width'))))
    height = int(round(_length(root_attrs.get('height'))))
    view_box = [float(part) for part in re.split(r'[\s,]+', root_attrs.get('viewBox', '').strip())
                if part] if root_attrs.get('viewBox') else []
    if len(view_box) != 4:
        view_box = [0.0, 0.0, float(width), float(height)]
    if width <= 0 or height <= 0:
        width, height = int(round(view_box[2])), int(round(view_box[3]))
    if width <= 0 or height <= 0 or width > 4096 or height > 4096:
        return None
    scale_x = width / view_box[2] if view_box[2] else 1.0
    scale_y = height / view_box[3] if view_box[3] else 1.0
    style_match = re.search(r'<style\b[^>]*>(.*?)</style>', text, re.I | re.S)
    rules = _style_rules(style_match.group(1) if style_match else '', dark)
    shapes = []
    for match in re.finditer(r'<rect\b[^>]*>', text, re.I):
        attributes = _attributes(match.group(0))
        inline = _declarations(attributes.get('style', ''))
        fill_text = (inline.get('fill') or _rule_fill(rules, attributes)
                     or attributes.get('fill') or 'black')
        color = _color(fill_text)
        if color is None:
            continue
        x = _length(attributes.get('x', '0'))
        y = _length(attributes.get('y', '0'))
        shape_width = _length(attributes.get('width', '0'))
        shape_height = _length(attributes.get('height', '0'))
        if shape_width <= 0 or shape_height <= 0:
            continue
        shapes.append(((x - view_box[0]) * scale_x, (y - view_box[1]) * scale_y,
                       shape_width * scale_x, shape_height * scale_y, color))
    if not shapes:
        return None
    pixels = bytearray(width * height * 4)
    for left, top, shape_width, shape_height, (red, green, blue, alpha) in shapes:
        x0 = max(0, int(round(left)))
        y0 = max(0, int(round(top)))
        x1 = min(width, int(round(left + shape_width)))
        y1 = min(height, int(round(top + shape_height)))
        for row in range(y0, y1):
            row_start = row * width * 4
            for column in range(x0, x1):
                offset = row_start + column * 4
                pixels[offset:offset + 4] = bytes((red, green, blue, alpha))
    return width, height, pixels


def svg_image(data, dark=False):
    """A native ``RasterImage`` for an SVG payload, or ``None`` when unsupported."""
    result = rasterize_svg(data, dark=dark)
    if result is None:
        return None
    width, height, pixels = result
    try:
        from pyv8c._native import RasterImage
        return RasterImage.from_rgba(width, height, bytes(pixels))
    except Exception:
        return None
