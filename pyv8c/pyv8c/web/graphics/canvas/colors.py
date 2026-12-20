"""Parse CSS colors used for canvas painting."""

import colorsys
import math
import re

from ...css.colors import NAMED_COLORS


def parses_as_color(value):
    return parse_color(value) is not None or _parse_color_function(value) is not None


def canvas_color(value, color_space="srgb"):
    red, green, blue, alpha = canvas_color_float(value, color_space)
    return (_unorm8(red, color_space), _unorm8(green, color_space),
            _unorm8(blue, color_space), math.floor(alpha * 255 + 0.5))


def _fraction(text):
    value = float(text.removesuffix('%'))
    if not math.isfinite(value):
        raise ValueError("non-finite color component")
    return value / 100 if text.endswith('%') else value


def _clamp(value):
    return max(0.0, min(1.0, value))


def _hue(text):
    angle = re.fullmatch(r'([+-]?(?:\d*\.\d+|\d+\.?)(?:e[+-]?\d+)?)(deg|grad|rad|turn)?', text)
    if angle is None:
        raise ValueError("invalid hue")
    return float(angle[1]) * {None: 1/360, 'deg': 1/360, 'grad': 1/400,
                              'rad': 1/math.tau, 'turn': 1}[angle[2]] % 1


def parse_color(value):
    """Return straight RGB and an alpha fraction, or None for an invalid color."""
    text = str(value).strip().lower()
    if text in NAMED_COLORS:
        argb = NAMED_COLORS[text]
        return (argb >> 16 & 255, argb >> 8 & 255, argb & 255, (argb >> 24) / 255)
    if re.fullmatch(r'#[0-9a-f]+', text):
        digits = text[1:]
        if len(digits) in (3, 4):
            digits = ''.join(channel * 2 for channel in digits)
        if len(digits) in (6, 8):
            red, green, blue, alpha = bytes.fromhex(digits.ljust(8, 'f'))
            return red, green, blue, alpha / 255
    match = re.fullmatch(r'(rgba?|hsla?|hwb)\(([^()]*)\)', text)
    if match is None:
        return None
    name, arguments = match.groups()
    if ',' in arguments:
        components = [part.strip() for part in arguments.split(',')]
    else:
        channels, slash, opacity = arguments.partition('/')
        components = channels.split()
        if slash:
            components.append(opacity.strip())
    if len(components) not in (3, 4):
        return None
    try:
        alpha = _clamp(_fraction(components[3])) if len(components) == 4 else 1.0
        if name.startswith('rgb'):
            rgb = [_clamp(_fraction(part) / (1 if part.endswith('%') else 255))
                   for part in components[:3]]
        elif name.startswith('hsl'):
            hue, saturation, lightness = components[:3]
            rgb = colorsys.hls_to_rgb(_hue(hue), _clamp(_fraction(lightness)),
                                     _clamp(_fraction(saturation)))
        else:
            hue, white, black = components[:3]
            white, black = _clamp(_fraction(white)), _clamp(_fraction(black))
            if white + black >= 1:
                rgb = [white / (white + black)] * 3
            else:
                rgb = [channel * (1 - white - black) + white
                       for channel in colorsys.hsv_to_rgb(_hue(hue), 1, 1)]
        return (*(math.floor(channel * 255 + 0.5) for channel in rgb), alpha)
    except (ValueError, OverflowError):
        return None


def number_text(value):
    """How Chromium's ``String::Number`` spells a double in its messages."""
    if math.isnan(value): return "NaN"
    if math.isinf(value): return "Infinity" if value > 0 else "-Infinity"
    return f"{value:g}"


def serialize_color(rgba):
    """Chrome's canvas serialization: opaque as hex, translucent as ``rgba()``."""
    red, green, blue, alpha = rgba
    if alpha >= 1: return f"#{red:02x}{green:02x}{blue:02x}"
    return f"rgba({red}, {green}, {blue}, {number_text(round(alpha, 3))})"


# -- CSS color() and canvas color-space conversion -------------------------------

#: Display P3 to sRGB and back, measured from Chrome 159 on this Mac.  The two
#: matrices are not exact inverses, which is why a P3 colour painted on a P3 canvas
#: can shift by a tiny amount before it is stored.
_P3_TO_SRGB = (
    (1.22481609, -0.22511468, 0.00000401),
    (-0.04203827, 1.04214705, 0.00001130),
    (-0.01962346, -0.07863561, 1.09841904),
)
_SRGB_TO_P3 = (
    (0.82254888, 0.17769826, -0.00000483),
    (0.03319054, 0.96672396, -0.00001007),
    (0.01707551, 0.07239633, 0.91037964),
)
_COLOR_FUNCTIONS = frozenset(("srgb", "srgb-linear", "display-p3"))


def _srgb_decode(value):
    sign = -1.0 if value < 0 else 1.0
    magnitude = abs(value)
    if magnitude <= 0.04045:
        return sign * magnitude / 12.92
    return sign * ((magnitude + 0.055) / 1.055) ** 2.4


def _srgb_encode(value):
    sign = -1.0 if value < 0 else 1.0
    magnitude = abs(value)
    if magnitude <= 0.0031308:
        return sign * magnitude * 12.92
    return sign * (1.055 * magnitude ** (1 / 2.4) - 0.055)


def _multiply(matrix, values):
    return tuple(sum(matrix[row][column] * values[column] for column in range(3))
                 for row in range(3))


def _parse_color_function(value):
    match = re.fullmatch(r"color\(\s*([a-z0-9-]+)\s+([^()]*)\)", str(value).strip().lower())
    if match is None or match[1] not in _COLOR_FUNCTIONS:
        return None
    space = match[1]
    channels, slash, alpha_text = match[2].partition("/")
    parts = channels.split()
    if len(parts) != 3 or len(parts[0]) == 0:
        return None
    try:
        components = []
        for part in parts:
            if part == "none":
                components.append(0.0)
            elif part.endswith("%"):
                number = float(part[:-1]) / 100
                if not math.isfinite(number):
                    raise ValueError("non-finite color component")
                components.append(number)
            else:
                number = float(part)
                if not math.isfinite(number):
                    raise ValueError("non-finite color component")
                components.append(number)
        if slash:
            alpha_text = alpha_text.strip()
            if not alpha_text:
                return None
            alpha = float(alpha_text[:-1]) / 100 if alpha_text.endswith("%") else float(alpha_text)
            if not math.isfinite(alpha):
                raise ValueError("non-finite alpha")
            alpha = _clamp(alpha)
        else:
            alpha = 1.0
    except ValueError:
        return None
    return space, tuple(components), alpha


def parse_color_components(value):
    """A CSS colour as ``(space, encoded components, alpha fraction)``."""
    parsed = _parse_color_function(value)
    if parsed is not None:
        return parsed
    legacy = parse_color(value)
    if legacy is None:
        return None
    red, green, blue, alpha = legacy
    return "srgb", (red / 255, green / 255, blue / 255), alpha


def _components_to_space(space, components, target):
    if space == target:
        return components
    if space == "srgb-linear":
        linear = components
    elif space == "srgb":
        linear = tuple(_srgb_decode(component) for component in components)
    else:
        linear = _multiply(_P3_TO_SRGB,
                           tuple(_srgb_decode(component) for component in components))
    if target == "srgb":
        return tuple(_srgb_encode(component) for component in linear)
    return tuple(_srgb_encode(component) for component in _multiply(_SRGB_TO_P3, linear))


def _unorm8(value, color_space):
    clamped = _clamp(value)
    # The P3 raster path rounds a value sitting exactly on half a step down, as
    # Chrome's colour transform does after its P3 round trip.
    bias = 0.5 if color_space == "srgb" else 0.5 - 1e-9
    return int(math.floor(clamped * 255 + bias))


def canvas_color_float(value, color_space="srgb"):
    """A CSS colour converted to *color_space*, with components still floats."""
    components = parse_color_components(value)
    if components is None:
        return 0.0, 0.0, 0.0, 1.0
    space, values, alpha = components
    red, green, blue = _components_to_space(space, values, color_space)
    return red, green, blue, _clamp(alpha)


def convert_rgba_space(values, source, target):
    """Convert flat straight RGBA floats from *source* to *target* colour space."""
    if source == target:
        return values
    out = []
    for index in range(0, len(values), 4):
        red, green, blue = _components_to_space(source, tuple(values[index:index + 3]), target)
        out.extend((red, green, blue, values[index + 3]))
    return out
