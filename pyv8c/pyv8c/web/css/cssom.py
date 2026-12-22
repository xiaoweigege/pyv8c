"""CSSStyleDeclaration and its live inline and computed views."""
from pyv8c import pyv8
from pyv8c.pyv8.flag import V8Attribute
from ...idl import interface
from ...foundation.arguments import MISSING, dom_string, integer, missing_error
from ..dom.utils import OBJECT_PROTOTYPE_NAMES, dash_name as _dash_name
from .values import length_math, serialize_computed_length
from .serialization import serialize_computed_transform
from .computed_defaults import COMPUTED_NAMES, default_value
from .properties import _CAMEL_NAMES, _canonical, supported

from .parser import (_NAME_RE, _BOX_SIDES, _property_name, _normalize_value,
                     _valid_width, _valid_font, _color_declaration, _canonical_absolute_length,
                     _expand_box_conflicts, _serialize_declarations, _box_values, _box_quad,
                     _space_parts, parse_declarations, _top_level_important,
                     parse_border_shorthand, parse_border_radius_shorthand,
                     serialize_border_radius_corners, _BORDER_RADIUS_CORNERS,
                     BORDER_LONGHAND_NAMES, BORDER_IMAGE_NAMES, _CSS_WIDE_KEYWORDS,
                     _BORDER_IMAGE_DEFAULTS)

_OBJECT_NAMES = OBJECT_PROTOTYPE_NAMES | {
    "cssText", "length", "parentRule", "cssFloat", "getPropertyPriority",
    "getPropertyValue", "item", "removeProperty", "setProperty",
}

#: Logical box longhands read through their physical counterpart in horizontal flow.
_LOGICAL_SIDES = {
    "margin-block-start": "margin-top", "margin-block-end": "margin-bottom",
    "margin-inline-start": "margin-left", "margin-inline-end": "margin-right",
    "padding-block-start": "padding-top", "padding-block-end": "padding-bottom",
    "padding-inline-start": "padding-left", "padding-inline-end": "padding-right",
    "inset-block-start": "top", "inset-block-end": "bottom",
    "inset-inline-start": "left", "inset-inline-end": "right",
}

#: Computed shorthands built from their longhands rather than stored verbatim.
_DERIVED_SHORTHANDS = frozenset((
    'font', 'margin', 'padding', 'margin-block', 'margin-inline',
    'padding-block', 'padding-inline', 'border', 'border-top', 'border-right',
    'border-bottom', 'border-left',
))

_VERTICAL_MODES = frozenset((
    'vertical-rl', 'vertical-lr', 'sideways-rl', 'sideways-lr',
))

_LOGICAL_RADIUS_CORNERS = frozenset((
    'border-start-start-radius', 'border-start-end-radius',
    'border-end-start-radius', 'border-end-end-radius',
))
_LOGICAL_RADIUS_AXES = {
    'border-start-start-radius': ('block-start', 'inline-start'),
    'border-start-end-radius': ('block-start', 'inline-end'),
    'border-end-start-radius': ('block-end', 'inline-start'),
    'border-end-end-radius': ('block-end', 'inline-end'),
}
_BORDER_SHORTHAND_SIDES = {
    'border': ('top', 'right', 'bottom', 'left'),
    'border-top': ('top',), 'border-right': ('right',),
    'border-bottom': ('bottom',), 'border-left': ('left',),
    'border-block': ('block-start', 'block-end'),
    'border-inline': ('inline-start', 'inline-end'),
    'border-block-start': ('block-start',), 'border-block-end': ('block-end',),
    'border-inline-start': ('inline-start',), 'border-inline-end': ('inline-end',),
}
_LOGICAL_BORDER_LONGHAND_BASES = ('border-block-start', 'border-block-end',
                                  'border-inline-start', 'border-inline-end')
_CURRENTCOLOR_SHORTHANDS = frozenset((
    'column-rule', 'webkit-column-rule', 'row-rule', 'rule',
    'text-emphasis', 'webkit-text-emphasis', 'webkit-text-stroke',
))


def _css_dash(name):
    """camelCase CSS property name to dashed form, keeping Blink's -webkit- prefix."""
    dashed = _dash_name(name)
    return '-' + dashed if dashed.startswith('webkit-') else dashed


def _border_side_map(computed):
    mode = str(computed.get('writing-mode') or 'horizontal-tb').strip().lower()
    rtl = str(computed.get('direction') or 'ltr').strip().lower() == 'rtl'
    if mode in ('vertical-rl', 'sideways-rl'):
        block = ('right', 'left')
    elif mode in ('vertical-lr', 'sideways-lr'):
        block = ('left', 'right')
    else:
        block = ('top', 'bottom')
    if mode in _VERTICAL_MODES:
        inline = ('bottom', 'top') if rtl else ('top', 'bottom')
    else:
        inline = ('right', 'left') if rtl else ('left', 'right')
    return {'block-start': block[0], 'block-end': block[1],
            'inline-start': inline[0], 'inline-end': inline[1]}


def _logical_radius_corner(name, computed):
    block_side, inline_side = _LOGICAL_RADIUS_AXES[name]
    sides = _border_side_map(computed)
    block, inline = sides[block_side], sides[inline_side]
    vertical, horizontal = (block, inline) if block in ('top', 'bottom') else (inline, block)
    return f'border-{vertical}-{horizontal}-radius'


def _border_physical_sides(name, computed):
    sides = _BORDER_SHORTHAND_SIDES.get(name)
    if sides is None:
        return None
    if all(side in _BOX_SIDES for side in sides):
        return sides
    mapping = _border_side_map(computed)
    return tuple(side if side in _BOX_SIDES else mapping[side] for side in sides)


def _logical_border_longhand(name):
    for base in _LOGICAL_BORDER_LONGHAND_BASES:
        for kind in ('width', 'style', 'color'):
            if name == f'{base}-{kind}':
                return base, kind
    return None


def _font_shorthand(computed):
    """Blink's serialization of the computed ``font`` shorthand."""
    size = computed.get('font-size') or '16px'
    family = computed.get('font-family') or 'sans-serif'
    line_height = computed.get('line-height') or 'normal'
    parts = []
    style = computed.get('font-style', 'normal')
    if style and style != 'normal':
        parts.append(style)
    variant = computed.get('font-variant', 'normal')
    if variant and variant != 'normal':
        parts.append(variant)
    weight = computed.get('font-weight', '400')
    if weight and str(weight) != '400':
        parts.append(str(weight))
    stretch = computed.get('font-stretch', '100%')
    if stretch and str(stretch) not in ('100%', 'normal'):
        parts.append(str(stretch))
    parts.append(f'{size} / {line_height}' if line_height not in ('', 'normal')
                 else str(size))
    parts.append(str(family))
    return ' '.join(parts)


@interface("CSSStyleDeclaration", None)
class CSSStyleDeclaration:
    #: Indexed handlers describe host data; iteration exposure belongs to the IDL baseline.
    __idl_overrides__ = {
        "interface": {
            "index_del": "__v8_index_del__",
            "index_enum": "__v8_index_enum__",
            "index_get": "__v8_index_get__",
            "index_query": "__v8_index_query__",
            "index_set": "__v8_index_set__",
            "length": 0,
            "name_del": "__v8_name_del__",
            "name_enum": "__v8_name_enum__",
            "name_get": "__v8_name_get__",
            "name_query": "__v8_name_query__",
            "name_set": "__v8_name_set__"
        }
    }
    def __init__(self, element=None, block=None, parent_rule=None, computed=None, **_):
        self._element = element
        self._parent_rule = parent_rule
        #: A rule's style is a declaration block rather than an element's attribute, so
        #: the two read from different places and only one of them is ever set.
        self._block = None if block is None else parse_declarations(str(block))
        #: A computed style reads the cascade instead, and nothing writes it back.
        self._computed = computed
        self._inline_cache = None
        self._computed_size_cell = None
    def _declarations(self):
        if self._block is not None:
            return list(self._block)
        if self._computed is not None:
            return self._computed_declarations(self._computed(None))
        raw = str(self._element.attributes.get("style", "")) if self._element is not None else ""
        cached = self._inline_cache
        if cached is None or cached[0] != raw:
            exact = (getattr(self._element, '_inline_exact_declarations', None)
                     if self._element is not None else None)
            declarations = (exact[1] if exact is not None and exact[0] == raw
                            else tuple(parse_declarations(raw)))
            cached = self._inline_cache = (raw, declarations)
        return list(cached[1])
    @staticmethod
    def _computed_declarations(values):
        return [(name, serialize_computed_length(name, value), "")
                for name, value in values.items() if value not in ("", None)]

    def _write(self, declarations):
        if self._computed is not None:
            return
        if self._block is not None:
            self._block = list(declarations)
            if self._parent_rule is not None:
                sheet = self._parent_rule._owner_sheet()
                if sheet is not None:
                    sheet.rules_changed()
            return
        if self._element is None: return
        previous_text = str(self._element.attributes.get('style', ''))
        previous_math = getattr(self._element, '_inline_math_values', None)
        retained_math = (previous_math[1] if previous_math is not None
                         and previous_math[0] == previous_text else {})
        text = _serialize_declarations(declarations)
        # Chromium leaves the attribute behind and empties it, so removing the last
        # declaration reads back as "" rather than null.
        if text: self._element.attributes["style"] = text
        elif "style" in self._element.attributes: self._element.attributes["style"] = ""
        # Attribute writes through setAttribute remain visible: _declarations
        # checks the exact text before reusing this declaration block.
        self._inline_cache = (text, tuple(declarations))
        self._element._inline_exact_declarations = (text, tuple(declarations))
        retained_math = {name: pair for name, pair in retained_math.items()
                         if any(n == name and v == pair[0] for n, v, _ in declarations)}
        self._element._inline_math_values = (text, retained_math)
    def _set(self, name, value, priority=""):
        if self._computed is not None:
            return
        name = _property_name(name)
        if not name: return
        priority = str(dom_string(priority)).strip().lower()
        if priority and priority != "important": return
        if _top_level_important(str(dom_string(value))):
            return
        value = _normalize_value(value); priority = "important" if priority == "important" else ""
        if (name == 'width' and value and not _valid_width(value)
                or name == 'font' and value and not _valid_font(value)):
            return
        value = _color_declaration(name, value)
        if value is None:
            return
        exact_math = (length_math(value) if name in ('width', 'height')
                      and value.lower().startswith('calc(') and '%' not in value else None)
        value = _canonical_absolute_length(name, value)
        if name == 'all':
            lowered = value.lower()
            if lowered not in _CSS_WIDE_KEYWORDS:
                return
            self._write([('all', lowered, priority)])
            return
        if name == 'border':
            expanded = parse_border_shorthand(value) if value else ()
            if expanded is None:
                return
            declarations = [item for item in self._declarations()
                            if item[0] != 'border' and item[0] not in BORDER_LONGHAND_NAMES]
            declarations.extend((longhand, component, priority)
                                for longhand, component in expanded)
            self._write(declarations)
            return
        declarations = []
        replaced = False
        for item in self._declarations():
            if item[0] != name:
                declarations.append(item)
            elif not replaced:
                replaced = True
                if value: declarations.append((name, value, priority))
        if not replaced and value:
            declarations.append((name, value, priority))
        self._write(_expand_box_conflicts(declarations))
        if self._element is not None and exact_math is not None:
            text, math_values = self._element._inline_math_values
            math_values[name] = (value, exact_math)
    def _value(self, name):
        name = _property_name(name)
        computed = self._computed(name) if self._computed is not None else None
        if computed is None:
            declarations = self._declarations()
            direct = None
            direct_index = all_index = -1
            all_value = None
            for index, (declared, declared_value, _) in enumerate(declarations):
                if declared == name:
                    direct, direct_index = declared_value, index
                elif declared == 'all':
                    all_value, all_index = declared_value, index
            if (name != 'all' and all_value is not None and not name.startswith('--')
                    and supported(name) and (direct is None or all_index > direct_index)):
                return all_value
            if direct is not None:
                if (name == 'all' and any(declared != 'all' and not declared.startswith('--')
                                          for declared, _, _ in declarations)):
                    return ''
                if name == 'transform':
                    direct = serialize_computed_transform(direct)
                return serialize_computed_length(name, direct)
            if name in ('overflow-x', 'overflow-y', 'overflow-block', 'overflow-inline'):
                shorthand = next((v for n, v, _ in declarations if n == 'overflow'), None)
                parts = _space_parts(shorthand) if shorthand is not None else None
                if parts and 1 <= len(parts) <= 2:
                    first = parts[0]
                    second = parts[1] if len(parts) == 2 else first
                    return first if name in ('overflow-x', 'overflow-inline') else second
            if name == 'overflow':
                x = next((v for n, v, _ in declarations if n == 'overflow-x'), None)
                y = next((v for n, v, _ in declarations if n == 'overflow-y'), None)
                if x is not None and y is not None:
                    return x if x == y else f'{x} {y}'
            if name in _BORDER_RADIUS_CORNERS:
                radius = next((v for n, v, _ in declarations if n == 'border-radius'), None)
                parts = parse_border_radius_shorthand(radius) if radius is not None else None
                if parts is not None:
                    return dict(parts).get(name, "")
        else:
            if self._element is not None and name in (
                    'transform-origin', 'perspective-origin', 'left', 'top'):
                override = self._element._computed_layout_override(name, computed)
                if override is not None:
                    return override
            direct = None if name in _DERIVED_SHORTHANDS else computed.get(name)
            if direct in ("", None) and name in _LOGICAL_SIDES:
                direct = computed.get(_LOGICAL_SIDES[name])
            if direct in ("", None) and name in _LOGICAL_RADIUS_CORNERS:
                direct = computed.get(_logical_radius_corner(name, computed))
            if direct not in ("", None):
                if name == 'caret-color' and str(direct).strip().lower() == 'auto':
                    direct = self._value('color')
                if name == 'transform':
                    direct = serialize_computed_transform(direct)
                return serialize_computed_length(name, direct)
            declarations = (self._computed_declarations(computed)
                            if name in ('margin', 'padding') or name.startswith(('margin-', 'padding-'))
                            else ())
        if name in ('margin', 'padding', 'margin-block', 'margin-inline',
                    'padding-block', 'padding-inline'):
            base, _, axis = name.partition('-')
            sides = (("top", "bottom") if axis == "block" else ("left", "right")
                     if axis == "inline" else _BOX_SIDES)
            if computed:
                items = [next(((computed.get(f'{base}-{side}'), '')
                               for _ in (0,) if computed.get(f'{base}-{side}')
                               not in (None, "")), None) for side in sides]
            else:
                items = [next(((v, p) for n, v, p in declarations
                               if n == f'{base}-{side}'), None) for side in sides]
            if all(item is not None for item in items) and len({item[1] for item in items}) == 1:
                if len(sides) == 2:
                    first, second = (item[0] for item in items)
                    return first if first == second else f'{first} {second}'
                top, right, bottom, left = (item[0] for item in items)
                if left == right:
                    if bottom == top:
                        return top if right == top else f'{top} {right}'
                    return f'{top} {right} {bottom}'
                return f'{top} {right} {bottom} {left}'
        for shorthand in ('padding', 'margin'):
            if name.startswith(shorthand + '-') and name[len(shorthand)+1:] in _BOX_SIDES:
                value = next((v for n, v, _ in declarations if n == shorthand), None)
                parts = _box_values(value) if value is not None else None
                if parts is not None:
                    return parts[_BOX_SIDES.index(name[len(shorthand)+1:])]
        if computed is None:
            if name in ('border-width', 'border-style', 'border-color'):
                kind = name.split('-', 1)[1]
                sides = [next((v for n, v, _ in declarations
                               if n == f'border-{side}-{kind}'), None) for side in _BOX_SIDES]
                if all(value is not None for value in sides):
                    return _box_quad(*sides)
            if name in ('border', 'border-top', 'border-right', 'border-bottom', 'border-left'):
                sides = _BOX_SIDES if name == 'border' else (name.split('-', 1)[1],)
                boxes = []
                for side in sides:
                    width = next((v for n, v, _ in declarations if n == f'border-{side}-width'), None)
                    style = next((v for n, v, _ in declarations if n == f'border-{side}-style'), None)
                    color = next((v for n, v, _ in declarations if n == f'border-{side}-color'), None)
                    if width is None or style is None or color is None:
                        boxes = None
                        break
                    boxes.append((width, style, color))
                if boxes and len(set(boxes)) == 1:
                    width, style, color = boxes[0]
                    if all(value.lower() in _CSS_WIDE_KEYWORDS for value in (width, style, color)) and (
                            width.lower() == style.lower() == color.lower()):
                        return width
                    parts = []
                    if width.lower() != 'medium':
                        parts.append(width)
                    if style.lower() != 'none':
                        parts.append(style)
                    if color.lower() != 'currentcolor':
                        parts.append(color)
                    if parts:
                        return ' '.join(parts)
                return ""
            if name == 'border-image':
                values = [next((v for n, v, _ in declarations if n == image_name), None)
                          for image_name in BORDER_IMAGE_NAMES]
                if all(value is not None for value in values):
                    if values == [value for _, value in _BORDER_IMAGE_DEFAULTS]:
                        return 'none'
                    return ' '.join(values)
        if computed:
            if name in ('min-width', 'min-height'):
                parent = getattr(self._element, 'parentElement', None)
                if parent is not None:
                    from .cascade import computed_style
                    if computed_style(parent).get('display') in ('flex', 'inline-flex', 'grid', 'inline-grid'):
                        return 'auto'
                return '0px'
            if name.startswith('background-') and 'background' in computed:
                return ''
            if name in ('top', 'right', 'bottom', 'left') and 'inset' in computed:
                return ''
            if name == 'transition-duration' and 'transition' in computed:
                return ''
            if name == 'animation-duration' and 'animation' in computed:
                return ''
            if name == 'flex-direction' and 'flex-flow' in computed:
                return ''
            blocked_by = {
                'text-decoration-line': ('text-decoration',),
                'align-items': ('place-items',), 'justify-content': ('place-content',),
                'gap': ('row-gap', 'column-gap'),
                'inset': ('top', 'right', 'bottom', 'left'),
            }
            if any(key in computed for key in blocked_by.get(name, ())):
                return ''
            if name == 'font':
                return _font_shorthand(computed)
            if name == 'border-radius':
                corners = [self._value(corner) for corner in _BORDER_RADIUS_CORNERS]
                if all(corner not in ('', None) for corner in corners):
                    return serialize_border_radius_corners(corners)
                return ''
            if name == 'outline':
                width = (computed.get('outline-width') or default_value('outline-width')
                         or '3px')
                style = (computed.get('outline-style') or default_value('outline-style')
                         or 'none')
                color = computed.get('outline-color') or self._value('color')
                if str(color).lower() == 'currentcolor':
                    color = self._value('color')
                return f'{width} {style} {color}'
            logical_border = _logical_border_longhand(name)
            if logical_border is not None:
                base, kind = logical_border
                sides = _border_physical_sides(base, computed)
                if sides:
                    return self._value(f'border-{sides[0]}-{kind}') or ''
            for axis in ('block', 'inline'):
                for kind in ('width', 'style', 'color'):
                    if name == f'border-{axis}-{kind}':
                        sides = _border_physical_sides(f'border-{axis}', computed)
                        values = [self._value(f'border-{side}-{kind}') or ''
                                  for side in sides]
                        if len(values) == 2:
                            return (values[0] if values[0] == values[1]
                                    else f'{values[0]} {values[1]}')
                        return ''
            if name in ('border-width', 'border-style', 'border-color'):
                kind = name.split('-', 1)[1]
                sides = [self._value(f'border-{side}-{kind}') or '' for side in _BOX_SIDES]
                if all(sides):
                    return _box_quad(*sides)
                return ''
            if name in _BORDER_SHORTHAND_SIDES:
                sides = _border_physical_sides(name, computed)
                color = self._value('color')
                boxes = []
                for side in sides:
                    width = computed.get(f'border-{side}-width') or '0px'
                    style = computed.get(f'border-{side}-style') or 'none'
                    edge = computed.get(f'border-{side}-color') or color
                    if str(edge).lower() == 'currentcolor':
                        edge = color
                    if style in ('none', 'hidden'):
                        width = '0px'
                    boxes.append((width, style, edge))
                if all(box == boxes[0] for box in boxes):
                    return ' '.join(boxes[0])
                return ''
            if name == 'outline-color' and not any(key.startswith('outline') for key in computed):
                return self._value('color')
            if name.startswith('border-') and not any(
                    key in ('border', 'border-width', 'border-style', 'border-color')
                    or any(key == f'border-{side}' or key.startswith(f'border-{side}-')
                           for side in _BOX_SIDES) for key in computed):
                if name.endswith('-style'):
                    return 'none'
                if name.endswith('-width') and not name.startswith('border-image-'):
                    return '0px'
                if name.endswith('-color'):
                    return self._value('color')
            default = default_value(_canonical(name))
            color = self._value('color')
            if (default == 'rgb(0, 0, 0)' and name.endswith('-color')
                    and name not in ('fill', 'stroke', 'stop-color', 'flood-color',
                                     'lighting-color')):
                return color
            if (default and 'rgb(0, 0, 0)' in default
                    and _canonical(name) in _CURRENTCOLOR_SHORTHANDS):
                return default.replace('rgb(0, 0, 0)', color)
            return default
        return ""
    def get_cssText(self):
        if self._computed is not None:
            return ""
        return _serialize_declarations(self._declarations())
    def set_cssText(self, value):
        self._write(parse_declarations(dom_string(value)))
        if self._element is not None and self._computed is None:
            self._element._inline_math_values = (
                str(self._element.attributes.get('style', '')), {})
    def _indexed_names(self):
        if self._computed is not None:
            values = self._computed(None)
            if not values:
                return []
            return list(COMPUTED_NAMES) + [name for name in values if name.startswith('--')]
        names = []
        for name, value, _ in self._declarations():
            if self._block is None and name in ('padding', 'margin') and _box_values(value) is not None:
                names.extend(f'{name}-{side}' for side in _BOX_SIDES)
            else:
                names.append(name)
        return names
    def get_length(self): return len(self._indexed_names())
    def get_parentRule(self): return self._parent_rule or pyv8.Null
    def get_cssFloat(self): return self._value("float")
    def set_cssFloat(self, value): self._set("float", value)
    def fn_getPropertyPriority(self, name=MISSING, *_extra):
        if name is MISSING: raise missing_error("CSSStyleDeclaration", "getPropertyPriority", 1, 0)
        name = _property_name(name)
        if self._computed is not None:
            return ""
        declarations = self._declarations()
        direct = next((p for n, _, p in declarations if n == name), None)
        if direct is not None:
            return direct
        for shorthand in ('padding', 'margin'):
            if name.startswith(shorthand + '-') and name[len(shorthand)+1:] in _BOX_SIDES:
                return next((p for n, v, p in declarations
                             if n == shorthand and _box_values(v) is not None), "")
        return ""
    def fn_getPropertyValue(self, name=MISSING, *_extra):
        if name is MISSING: raise missing_error("CSSStyleDeclaration", "getPropertyValue", 1, 0)
        return self._value(name)
    def fn_item(self, index=MISSING, *_extra):
        if index is MISSING: raise missing_error("CSSStyleDeclaration", "item", 1, 0)
        index = integer(index); names = self._indexed_names()
        return names[index] if 0 <= index < len(names) else ""
    def fn_removeProperty(self, name=MISSING, *_extra):
        if name is MISSING: raise missing_error("CSSStyleDeclaration", "removeProperty", 1, 0)
        name = _property_name(name)
        old = self._value(name)
        if self._computed is not None:
            return old
        declarations = self._declarations()
        for shorthand in ('margin', 'padding'):
            if name.startswith(shorthand + '-') and name[len(shorthand)+1:] in _BOX_SIDES:
                declarations = _expand_box_conflicts(declarations, force=shorthand)
        remove = {name}
        if name in ('margin', 'padding'):
            remove.update(name + '-' + side for side in _BOX_SIDES)
        elif name == 'border':
            remove.update(BORDER_LONGHAND_NAMES)
        elif name in ('border-top', 'border-right', 'border-bottom', 'border-left'):
            remove.update(f'{name}-{kind}' for kind in ('width', 'style', 'color'))
        self._write([item for item in declarations if item[0] not in remove]); return old
    def fn_setProperty(self, name=MISSING, value=MISSING, priority="", *_extra):
        if name is MISSING: raise missing_error("CSSStyleDeclaration", "setProperty", 2, 0)
        if value is MISSING: raise missing_error("CSSStyleDeclaration", "setProperty", 2, 1)
        self._set(name, value, priority)
    def _named(self, name):
        if not isinstance(name, str) or name in _OBJECT_NAMES: return None
        dashed = _css_dash(name)
        if not _NAME_RE.match(dashed): return None
        value = self._value(dashed)
        if value: return value
        # A supported but undeclared property reads as ""; an unknown name stays undefined.
        return "" if supported(dashed) else None
    def _exists(self, name):
        """Whether the engine resolves this name to a property at all."""
        dashed = _css_dash(name)
        if not _NAME_RE.match(dashed): return False
        if supported(dashed): return True
        declared = _property_name(dashed)
        if self._computed is not None:
            return self._computed(declared).get(declared) not in ("", None)
        return any(_property_name(declared_name) == declared for declared_name, _, _ in self._declarations())
    def _native_computed_cell(self):
        """The cell C++ rereads used width/height from, after the first Python size get."""
        if self._computed is None:
            return None
        element = self._element
        if element is None or not element.isConnected:
            self._computed_size_cell = None
            return None
        document = element.ownerDocument
        boxes = getattr(getattr(document, '_layout_snapshot', None), 'boxes', None)
        used = getattr(boxes, 'used_css_size', None)
        if used is None or used(element, 'width') is None:
            self._computed_size_cell = None
            return None
        from ..dom.scrollbars import horizontal_scrollbar, vertical_scrollbar
        from .cascade import _document_style
        style = getattr(getattr(document, '_layout_snapshot', None), 'styles', {}).get(element) \
            or _document_style(element, document)
        box = boxes.get(element)
        if vertical_scrollbar(style, box) or horizontal_scrollbar(style, box):
            self._computed_size_cell = None
            return None
        key = boxes.keys_by_node.get(element)
        stamp = getattr(getattr(document, '_native_layout_document', None), 'geometry_stamp', None)
        if key is None or stamp is None:
            self._computed_size_cell = None
            return None
        try:
            cell = pyv8.ComputedSizeCell(stamp, key)
        except (AttributeError, TypeError):
            return None
        self._computed_size_cell = cell
        return cell

    @classmethod
    def _facade_for_native(cls, element):
        from .cascade import computed_style_object
        document = getattr(element, 'ownerDocument', None)
        reader = getattr(document, '_layout_snapshot_reader', None)
        layout_snapshot = reader() if callable(reader) else (lambda *_args, **_kwargs: ({}, {}))
        return computed_style_object(element, layout_snapshot=layout_snapshot)

    def __v8_name_get__(self, name): return self._named(name)
    def __v8_name_set__(self, name, value):
        if not isinstance(name, str) or name in _OBJECT_NAMES: return None
        dashed = _css_dash(name)
        if not _NAME_RE.match(dashed): return None
        self._set(dashed, value); return True
    def __v8_name_query__(self, name):
        if not isinstance(name, str) or name in _OBJECT_NAMES: return None
        return 0 if self._exists(name) else None
    def __v8_name_del__(self, name):
        if isinstance(name, str) and name not in _OBJECT_NAMES: self._set(_css_dash(name), "")
        return True
    def __v8_name_enum__(self):
        """Every supported property, in the engine's own order.

        Declaring one changes no position and a custom property is not listed at all.
        """
        return list(_CAMEL_NAMES)
    def __v8_index_get__(self, index): return self.fn_item(index)
    def __v8_index_set__(self, index, value): return None
    def __v8_index_query__(self, index): return V8Attribute.ReadOnly if self.fn_item(index) else None
    def __v8_index_del__(self, index): return None
    def __v8_index_enum__(self): return self.get_length()


