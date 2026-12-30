"""``Sanitizer``: the configuration object behind the Sanitizer API.

Only the configuration surface is implemented here (construction, the mutators and
``get``/``removeUnsafe``); the HTML integration points (``setHTML`` and friends) are
not part of this engine yet.
"""

import json
from pathlib import Path

from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import (
    MISSING,
    IdlArgumentError,
    boolean,
    dictionary,
    dom_string,
    missing_error,
    sequence,
)
from ..page_errors import PageTypeError

_XHTML = "http://www.w3.org/1999/xhtml"
_DATA = Path(__file__).resolve().parent.parent.parent / "data"

#: A QName is ``(namespace, local_name)``; ``None`` is Blink's null namespace.
QName = tuple


def _utf16(text):
    return text.encode("utf-16-be", "surrogatepass")


def _qname_key(name):
    namespace, local = name
    return (namespace is not None, _utf16(namespace or ""), _utf16(local))


def _string_key(text):
    return _utf16(text)


def _sorted_qnames(names):
    return sorted(names, key=_qname_key)


def _sorted_strings(strings):
    return sorted(strings, key=_string_key)


def _is_undefined(value):
    return value is MISSING or value is pyv8.Undefined


def _load_json(name):
    with open(_DATA / name, encoding="utf-8") as handle:
        return json.load(handle)


def _data_qname(value, default_namespace):
    if isinstance(value, str):
        return (default_namespace, value)
    namespace = value.get("namespace", default_namespace)
    if namespace == "":
        namespace = None
    return (namespace, str(value["name"]))


def _data_attribute(value):
    return _data_qname(value, None)


class _BuiltinConfig:
    """The three static configurations built from Blink's JSON tables."""

    def __init__(self):
        raw_default = _load_json("sanitizer-default.json")
        self.default_safe = self._from_default(raw_default)
        self.baseline = self._from_baseline(_load_json("sanitizer-baseline.json"))
        self.non_replaceable = frozenset(
            _data_qname(item, _XHTML)
            for item in _load_json("sanitizer-nonreplaceable.json")
        )

    @staticmethod
    def _from_default(raw):
        state = Sanitizer.__new__(Sanitizer)
        state._allow_elements = set()
        state._remove_elements = None
        state._replace_elements = None
        state._allow_attrs = set()
        state._remove_attrs = None
        state._allow_attrs_per_element = {}
        state._remove_attrs_per_element = {}
        state._allow_pi = set()
        state._remove_pi = None
        for element in raw.get("elements", ()):
            name = _data_qname(element, _XHTML)
            state._allow_elements.add(name)
            if "attributes" in element:
                state._allow_attrs_per_element[name] = {
                    _data_attribute(attr) for attr in element["attributes"]
                }
            if "removeAttributes" in element:
                state._remove_attrs_per_element[name] = {
                    _data_attribute(attr) for attr in element["removeAttributes"]
                }
        for attr in raw.get("attributes", ()):
            state._allow_attrs.add(_data_attribute(attr))
        for attr in raw.get("removeAttributes", ()):
            state._remove_attrs = state._remove_attrs or set()
            state._remove_attrs.add(_data_attribute(attr))
        state._allow_pi = set(raw.get("processingInstructions", ()))
        if "removeProcessingInstructions" in raw:
            state._remove_pi = set(raw["removeProcessingInstructions"])
        state._data_attrs = bool(raw.get("dataAttributes", False))
        state._comments = bool(raw.get("comments", False))
        state._javascript_urls = bool(raw.get("javascriptURLs", False))
        return state

    @staticmethod
    def _from_baseline(raw):
        state = Sanitizer.__new__(Sanitizer)
        state._allow_elements = None
        state._remove_elements = {
            _data_qname(item, _XHTML) for item in raw.get("removeElements", ())
        }
        state._replace_elements = None
        state._allow_attrs = None
        state._remove_attrs = {
            _data_attribute(item) for item in raw.get("removeAttributes", ())
        }
        state._allow_attrs_per_element = {}
        state._remove_attrs_per_element = {}
        state._allow_pi = None
        state._remove_pi = set(raw.get("removeProcessingInstructions", ()))
        state._data_attrs = None
        state._comments = False
        state._javascript_urls = False
        return state




def _empty_state():
    state = Sanitizer.__new__(Sanitizer)
    state._allow_elements = None
    state._remove_elements = set()
    state._replace_elements = None
    state._allow_attrs = None
    state._remove_attrs = set()
    state._allow_attrs_per_element = {}
    state._remove_attrs_per_element = {}
    state._allow_pi = None
    state._remove_pi = set()
    state._data_attrs = None
    state._comments = None
    state._javascript_urls = None
    return state


def _copy_state(source):
    state = Sanitizer.__new__(Sanitizer)
    state._allow_elements = (None if source._allow_elements is None
                             else set(source._allow_elements))
    state._remove_elements = (None if source._remove_elements is None
                              else set(source._remove_elements))
    state._replace_elements = (None if source._replace_elements is None
                               else set(source._replace_elements))
    state._allow_attrs = (None if source._allow_attrs is None
                          else set(source._allow_attrs))
    state._remove_attrs = (None if source._remove_attrs is None
                           else set(source._remove_attrs))
    state._allow_attrs_per_element = {
        name: set(attrs) for name, attrs in source._allow_attrs_per_element.items()
    }
    state._remove_attrs_per_element = {
        name: set(attrs) for name, attrs in source._remove_attrs_per_element.items()
    }
    state._allow_pi = None if source._allow_pi is None else set(source._allow_pi)
    state._remove_pi = (None if source._remove_pi is None
                        else set(source._remove_pi))
    state._data_attrs = source._data_attrs
    state._comments = source._comments
    state._javascript_urls = source._javascript_urls
    return state


# --- WebIDL argument conversion -------------------------------------------------

def _fail(message):
    raise PageTypeError(message)


def _required_dom_member(settings, name, context, interface_name):
    value = settings.get(name, MISSING)
    if _is_undefined(value):
        _fail(f"{context}Failed to read the '{name}' property from "
              f"'{interface_name}': Required member is undefined.")
    return dom_string(value)


def _optional_namespace(settings, default, context):
    value = settings.get("namespace", MISSING)
    if _is_undefined(value):
        return default
    if value is None or value is pyv8.Null:
        return None
    text = dom_string(value)
    return None if text == "" else text


def _sequence_member(settings, name, context):
    value = settings.get(name, MISSING)
    if _is_undefined(value):
        return None
    try:
        return sequence(value)
    except IdlArgumentError as exc:
        _fail(f"{context}{exc}")


def _entry_dictionary(value, interface_name, context):
    if isinstance(value, (pyv8.JSObject, dict)):
        return dictionary(value)
    _fail(f"{context}The provided value is not of type '{interface_name}'.")


def _element_qname(value, *, with_attributes, context):
    """Return ``(qname, attributes, remove_attributes)``; lists mean present."""
    if isinstance(value, str):
        return (_XHTML, value), None, None
    if with_attributes:
        interface_name = "SanitizerElementNamespaceWithAttributes"
    else:
        interface_name = "SanitizerElementNamespace"
    settings = _entry_dictionary(value, interface_name, context)
    name = _required_dom_member(settings, "name", context,
                                "SanitizerElementNamespace")
    namespace = _optional_namespace(settings, _XHTML, context)
    if not with_attributes:
        return (namespace, name), None, None
    attributes = _sequence_member(settings, "attributes", context)
    remove_attributes = _sequence_member(settings, "removeAttributes", context)
    converted_attributes = None
    if attributes is not None:
        converted_attributes = []
        for item in attributes:
            attr, _ = _attribute_qname(item, context)
            converted_attributes.append(attr)
    converted_remove = None
    if remove_attributes is not None:
        converted_remove = []
        for item in remove_attributes:
            attr, _ = _attribute_qname(item, context)
            converted_remove.append(attr)
    return (namespace, name), converted_attributes, converted_remove


def _attribute_qname(value, context):
    """Return ``(qname, has_name)``."""
    if isinstance(value, str):
        return (None, value), True
    settings = _entry_dictionary(value, "SanitizerAttributeNamespace", context)
    name = _required_dom_member(settings, "name", context, "SanitizerAttributeNamespace")
    namespace = _optional_namespace(settings, None, context)
    return (namespace, name), True


def _pi_target(value, context):
    if isinstance(value, str):
        return value
    settings = _entry_dictionary(value, "SanitizerProcessingInstruction", context)
    return _required_dom_member(settings, "target", context,
                                "SanitizerProcessingInstruction")


# --- The interface --------------------------------------------------------------

@interface("Sanitizer", None)
class Sanitizer:
    """A sanitizer configuration, constructed from either a preset or a dictionary."""

    def __init__(self, configuration=MISSING, *_extra, **_):
        if configuration is MISSING or configuration is pyv8.Undefined:
            self.__dict__.update(_copy_state(_BUILTINS.default_safe).__dict__)
            return
        if isinstance(configuration, str):
            self._from_preset(configuration)
            return
        if isinstance(configuration, (pyv8.JSObject, dict)) or (
                configuration is None or configuration is pyv8.Null
                or isinstance(configuration, (list, tuple))):
            self._from_config(configuration)
            return
        # A primitive other than a string: the union picks the enum member, whose
        # conversion stringifies the value before failing.
        text = dom_string(configuration)
        self._from_preset(text)

    def _from_preset(self, preset):
        if preset != "default":
            raise PageTypeError(
                "Failed to construct 'Sanitizer': The provided value "
                f"'{preset}' is not a valid enum value of type SanitizerPresets.")
        self.__dict__.update(_copy_state(_BUILTINS.default_safe).__dict__)

    def _from_config(self, value):
        prefix = "Failed to construct 'Sanitizer': "
        settings = dictionary(value)
        all_new_entries = True

        allow_elements = None
        remove_elements = None
        replace_elements = None
        allow_attrs = None
        remove_attrs = None
        allow_per_element = {}
        remove_per_element = {}
        allow_pi = None
        remove_pi = None

        context = prefix + "Failed to read the 'elements' property from 'SanitizerConfig': "
        elements = _sequence_member(settings, "elements", context)
        if elements is not None:
            allow_elements = set()
            for item in elements:
                name, attrs, remove_attrs_el = _element_qname(
                    item, with_attributes=True, context=context)
                if name in allow_elements:
                    all_new_entries = False
                allow_elements.add(name)
                if attrs is not None:
                    if len(set(attrs)) != len(attrs):
                        all_new_entries = False
                    allow_per_element[name] = set(attrs)
                if remove_attrs_el is not None:
                    if len(set(remove_attrs_el)) != len(remove_attrs_el):
                        all_new_entries = False
                    remove_per_element[name] = set(remove_attrs_el)

        context = prefix + "Failed to read the 'removeElements' property from 'SanitizerConfig': "
        raw = _sequence_member(settings, "removeElements", context)
        if raw is not None:
            remove_elements = set()
            for item in raw:
                name, _, _ = _element_qname(item, with_attributes=False,
                                             context=context)
                if name in remove_elements:
                    all_new_entries = False
                remove_elements.add(name)

        context = prefix + ("Failed to read the 'replaceWithChildrenElements' property "
                            "from 'SanitizerConfig': ")
        raw = _sequence_member(settings, "replaceWithChildrenElements", context)
        if raw is not None:
            replace_elements = set()
            for item in raw:
                name, _, _ = _element_qname(item, with_attributes=False,
                                             context=context)
                if name in replace_elements:
                    all_new_entries = False
                replace_elements.add(name)

        context = prefix + "Failed to read the 'attributes' property from 'SanitizerConfig': "
        raw = _sequence_member(settings, "attributes", context)
        if raw is not None:
            allow_attrs = set()
            for item in raw:
                attr, _ = _attribute_qname(item, context)
                if attr in allow_attrs:
                    all_new_entries = False
                allow_attrs.add(attr)

        context = prefix + "Failed to read the 'removeAttributes' property from 'SanitizerConfig': "
        raw = _sequence_member(settings, "removeAttributes", context)
        if raw is not None:
            remove_attrs = set()
            for item in raw:
                attr, _ = _attribute_qname(item, context)
                if attr in remove_attrs:
                    all_new_entries = False
                remove_attrs.add(attr)

        context = prefix + ("Failed to read the 'processingInstructions' property from "
                            "'SanitizerConfig': ")
        raw = _sequence_member(settings, "processingInstructions", context)
        if raw is not None:
            allow_pi = set()
            for item in raw:
                target = _pi_target(item, context)
                if target in allow_pi:
                    all_new_entries = False
                allow_pi.add(target)

        context = prefix + ("Failed to read the 'removeProcessingInstructions' property "
                            "from 'SanitizerConfig': ")
        raw = _sequence_member(settings, "removeProcessingInstructions", context)
        if raw is not None:
            remove_pi = set()
            for item in raw:
                target = _pi_target(item, context)
                if target in remove_pi:
                    all_new_entries = False
                remove_pi.add(target)

        self._allow_elements = allow_elements
        self._remove_elements = remove_elements
        self._replace_elements = replace_elements
        self._allow_attrs = allow_attrs
        self._remove_attrs = remove_attrs
        self._allow_attrs_per_element = allow_per_element
        self._remove_attrs_per_element = remove_per_element
        self._allow_pi = allow_pi
        self._remove_pi = remove_pi

        comments = settings.get("comments", MISSING)
        self._comments = True if _is_undefined(comments) else boolean(comments)
        data = settings.get("dataAttributes", MISSING)
        if allow_attrs is not None or not _is_undefined(data):
            self._data_attrs = (boolean(data) if not _is_undefined(data) else True)
        else:
            self._data_attrs = None
        javascript_urls = settings.get("javascriptURLs", MISSING)
        self._javascript_urls = (boolean(javascript_urls)
                                 if not _is_undefined(javascript_urls) else True)

        if allow_elements is None and remove_elements is None:
            self._remove_elements = set()
        if allow_attrs is None and remove_attrs is None:
            self._remove_attrs = set()
        if allow_pi is None and remove_pi is None:
            self._remove_pi = set()

        if not (all_new_entries and self._is_valid()):
            raise PageTypeError(prefix + "Invalid Sanitizer configuration.")

    # --- queries ----------------------------------------------------------------

    def fn_get(self, *_extra):
        config = {}
        if self._allow_attrs is not None:
            config["attributes"] = [
                {"name": local, "namespace": pyv8.Null if namespace is None else namespace}
                for namespace, local in _sorted_qnames(self._allow_attrs)
            ]
        if self._comments is not None:
            config["comments"] = self._comments
        if self._data_attrs is not None:
            config["dataAttributes"] = self._data_attrs
        if self._allow_elements is not None:
            elements = []
            for namespace, local in _sorted_qnames(self._allow_elements):
                name = (namespace, local)
                element = {"name": local, "namespace": pyv8.Null if namespace is None else namespace}
                if name in self._allow_attrs_per_element:
                    element["attributes"] = [
                        {"name": attr_local,
                         "namespace": pyv8.Null if attr_namespace is None else attr_namespace}
                        for attr_namespace, attr_local in _sorted_qnames(
                            self._allow_attrs_per_element[name])
                    ]
                if name in self._remove_attrs_per_element:
                    element["removeAttributes"] = [
                        {"name": attr_local,
                         "namespace": pyv8.Null if attr_namespace is None else attr_namespace}
                        for attr_namespace, attr_local in _sorted_qnames(
                            self._remove_attrs_per_element[name])
                    ]
                if "attributes" not in element and "removeAttributes" not in element:
                    element["removeAttributes"] = []
                elements.append(element)
            config["elements"] = elements
        if self._javascript_urls is not None:
            config["javascriptURLs"] = self._javascript_urls
        if self._allow_pi is not None:
            config["processingInstructions"] = [
                {"target": target} for target in _sorted_strings(self._allow_pi)
            ]
        if self._remove_attrs is not None:
            config["removeAttributes"] = [
                {"name": local, "namespace": pyv8.Null if namespace is None else namespace}
                for namespace, local in _sorted_qnames(self._remove_attrs)
            ]
        if self._remove_elements is not None:
            config["removeElements"] = [
                {"name": local, "namespace": pyv8.Null if namespace is None else namespace}
                for namespace, local in _sorted_qnames(self._remove_elements)
            ]
        if self._remove_pi is not None:
            config["removeProcessingInstructions"] = [
                {"target": target} for target in _sorted_strings(self._remove_pi)
            ]
        if self._replace_elements is not None:
            config["replaceWithChildrenElements"] = [
                {"name": local, "namespace": pyv8.Null if namespace is None else namespace}
                for namespace, local in _sorted_qnames(self._replace_elements)
            ]
        return config

    # --- mutators ---------------------------------------------------------------

    def _element_member(self, value, with_attributes, member):
        if value is MISSING:
            raise missing_error("Sanitizer", member, 1, 0, constructor=False)
        context = f"Failed to execute '{member}' on 'Sanitizer': parameter 1: "
        return _element_qname(value, with_attributes=with_attributes,
                              context=context)

    def _attribute_member(self, value, member):
        if value is MISSING:
            raise missing_error("Sanitizer", member, 1, 0, constructor=False)
        context = f"Failed to execute '{member}' on 'Sanitizer': parameter 1: "
        attr, _ = _attribute_qname(value, context)
        return attr

    def fn_allowElement(self, element=MISSING, *_extra):
        name, attrs, remove_attrs = self._element_member(
            element, True, "allowElement")
        return self._allow_element(
            name,
            None if attrs is None else set(attrs),
            None if remove_attrs is None else set(remove_attrs),
        )

    def _allow_element(self, name, allow_attrs, remove_attrs):
        if self._allow_elements is not None:
            modified = False
            if self._replace_elements is not None and name in self._replace_elements:
                self._replace_elements.discard(name)
                modified = True
            if self._allow_attrs is not None:
                if allow_attrs is not None:
                    allow_attrs = allow_attrs - self._allow_attrs
                    if self._data_attrs is True:
                        allow_attrs = {attr for attr in allow_attrs
                                       if not attr[1].startswith("data-")}
                if remove_attrs is not None:
                    remove_attrs = {attr for attr in remove_attrs
                                    if attr in self._allow_attrs}
            else:
                if allow_attrs is not None:
                    if remove_attrs is not None:
                        allow_attrs = allow_attrs - remove_attrs
                        remove_attrs = None
                    if self._remove_attrs is not None:
                        allow_attrs = allow_attrs - self._remove_attrs
                if remove_attrs is not None:
                    if self._remove_attrs is not None:
                        remove_attrs = remove_attrs - self._remove_attrs
            if name not in self._allow_elements:
                self._allow_elements.add(name)
                if allow_attrs is not None:
                    self._allow_attrs_per_element[name] = set(allow_attrs)
                if remove_attrs is not None:
                    self._remove_attrs_per_element[name] = set(remove_attrs)
                return True
            current_allow = self._allow_attrs_per_element.get(name)
            if allow_attrs is None:
                allow_equal = name not in self._allow_attrs_per_element
            else:
                allow_equal = (current_allow is not None
                               and allow_attrs == current_allow)
            current_remove = self._remove_attrs_per_element.get(name)
            if remove_attrs is None:
                remove_equal = name not in self._remove_attrs_per_element
            else:
                remove_equal = (current_remove is not None
                                and remove_attrs == current_remove)
            if allow_equal and remove_equal:
                return modified
            self._allow_elements.add(name)
            self._allow_attrs_per_element.pop(name, None)
            if allow_attrs is not None:
                self._allow_attrs_per_element[name] = set(allow_attrs)
            self._remove_attrs_per_element.pop(name, None)
            if remove_attrs is not None:
                self._remove_attrs_per_element[name] = set(remove_attrs)
            return True
        if allow_attrs is not None or (remove_attrs is not None and remove_attrs):
            return False
        modified = False
        if self._replace_elements is not None and name in self._replace_elements:
            self._replace_elements.discard(name)
            modified = True
        if name not in self._remove_elements:
            return modified
        self._remove_elements.discard(name)
        return True

    def fn_removeElement(self, element=MISSING, *_extra):
        name, _, _ = self._element_member(element, False, "removeElement")
        return self._remove_element(name)

    def _remove_element(self, name):
        modified = False
        if self._replace_elements is not None and name in self._replace_elements:
            self._replace_elements.discard(name)
            modified = True
        if self._allow_elements is not None:
            removed = name in self._allow_elements
            self._allow_elements.discard(name)
            self._allow_attrs_per_element.pop(name, None)
            self._remove_attrs_per_element.pop(name, None)
            modified = modified or removed
        else:
            if name not in self._remove_elements:
                self._remove_elements.add(name)
                modified = True
        return modified

    def fn_replaceElementWithChildren(self, element=MISSING, *_extra):
        name, _, _ = self._element_member(element, False,
                                          "replaceElementWithChildren")
        if name in _BUILTINS.non_replaceable:
            return False
        if self._replace_elements is not None and name in self._replace_elements:
            return False
        if self._remove_elements is not None:
            self._remove_elements.discard(name)
        if self._allow_elements is not None:
            self._allow_elements.discard(name)
            self._allow_attrs_per_element.pop(name, None)
            self._remove_attrs_per_element.pop(name, None)
        if self._replace_elements is None:
            self._replace_elements = set()
        self._replace_elements.add(name)
        return True

    def fn_allowAttribute(self, attribute=MISSING, *_extra):
        name = self._attribute_member(attribute, "allowAttribute")
        return self._allow_attribute(name)

    def _allow_attribute(self, name):
        if self._allow_attrs is not None:
            if (self._data_attrs is True and name[0] is None
                    and name[1].startswith("data-")):
                return False
            if name in self._allow_attrs:
                return False
            if self._allow_elements is not None:
                for element, attrs in list(self._allow_attrs_per_element.items()):
                    if name in attrs:
                        self._allow_attrs_per_element[element] = attrs - {name}
            self._allow_attrs.add(name)
            return True
        if name not in self._remove_attrs:
            return False
        self._remove_attrs.discard(name)
        return True

    def fn_removeAttribute(self, attribute=MISSING, *_extra):
        name = self._attribute_member(attribute, "removeAttribute")
        return self._remove_attribute(name)

    def _remove_attribute(self, name):
        if self._allow_attrs is not None:
            modified = name in self._allow_attrs
            if self._allow_elements is not None:
                for element, attrs in list(self._allow_attrs_per_element.items()):
                    if name in attrs:
                        modified = True
                        self._allow_attrs_per_element[element] = attrs - {name}
                for element, attrs in list(self._remove_attrs_per_element.items()):
                    if name in attrs:
                        self._remove_attrs_per_element[element] = attrs - {name}
            self._allow_attrs.discard(name)
            return modified
        if name in self._remove_attrs:
            return False
        if self._allow_elements is not None:
            for element, attrs in list(self._allow_attrs_per_element.items()):
                if name in attrs:
                    self._allow_attrs_per_element[element] = attrs - {name}
            for element, attrs in list(self._remove_attrs_per_element.items()):
                if name in attrs:
                    self._remove_attrs_per_element[element] = attrs - {name}
        self._remove_attrs.add(name)
        return True

    def _pi_member(self, value, member):
        if value is MISSING:
            raise missing_error("Sanitizer", member, 1, 0, constructor=False)
        context = f"Failed to execute '{member}' on 'Sanitizer': parameter 1: "
        return _pi_target(value, context)

    def fn_allowProcessingInstruction(self, pi=MISSING, *_extra):
        target = self._pi_member(pi, "allowProcessingInstruction")
        if self._allow_pi is not None:
            if target in self._allow_pi:
                return False
            self._allow_pi.add(target)
            return True
        if target not in self._remove_pi:
            return False
        self._remove_pi.discard(target)
        return True

    def fn_removeProcessingInstruction(self, pi=MISSING, *_extra):
        target = self._pi_member(pi, "removeProcessingInstruction")
        if self._allow_pi is not None:
            modified = target in self._allow_pi
            self._allow_pi.discard(target)
            return modified
        if target in self._remove_pi:
            return False
        self._remove_pi.add(target)
        return True

    def fn_setComments(self, allow=MISSING, *_extra):
        if allow is MISSING:
            raise missing_error("Sanitizer", "setComments", 1, 0, constructor=False)
        old = self._comments
        self._comments = boolean(allow)
        return self._comments != old

    def fn_setDataAttributes(self, allow=MISSING, *_extra):
        if allow is MISSING:
            raise missing_error("Sanitizer", "setDataAttributes", 1, 0,
                                constructor=False)
        old = self._data_attrs
        self._data_attrs = boolean(allow)
        return self._data_attrs != old

    def fn_setJavascriptURLs(self, allow=MISSING, *_extra):
        if allow is MISSING:
            raise missing_error("Sanitizer", "setJavascriptURLs", 1, 0,
                                constructor=False)
        old = self._javascript_urls
        self._javascript_urls = boolean(allow)
        return self._javascript_urls != old

    def fn_removeUnsafe(self, *_extra):
        baseline = _BUILTINS.baseline
        changed = False
        for name in baseline._remove_elements:
            if self._remove_element(name):
                changed = True
        for name in baseline._remove_attrs:
            if self._remove_attribute(name):
                changed = True
        self._javascript_urls = False
        return changed

    # --- validation -------------------------------------------------------------

    def _is_valid(self):
        if self._allow_elements is not None and self._remove_elements is not None:
            return False
        if self._allow_pi is not None and self._remove_pi is not None:
            return False
        if self._allow_attrs is not None and self._remove_attrs is not None:
            return False
        if self._replace_elements is not None and not self._replace_elements.isdisjoint(
                _BUILTINS.non_replaceable):
            return False
        if self._replace_elements is not None:
            if self._allow_elements is not None and not self._allow_elements.isdisjoint(
                    self._replace_elements):
                return False
            if self._remove_elements is not None and not self._remove_elements.isdisjoint(
                    self._replace_elements):
                return False
        if self._allow_attrs is not None:
            if self._allow_elements is not None:
                for element in self._allow_elements:
                    allow = self._allow_attrs_per_element.get(element)
                    if allow is not None and not self._allow_attrs.isdisjoint(allow):
                        return False
                    remove = self._remove_attrs_per_element.get(element)
                    if remove is not None and not remove <= self._allow_attrs:
                        return False
                    if self._data_attrs is True and allow is not None:
                        if any(attr[1].startswith("data-") for attr in allow):
                            return False
            if self._data_attrs is True:
                if any(attr[1].startswith("data-") for attr in self._allow_attrs):
                    return False
        if self._remove_attrs is not None:
            if self._allow_elements is not None:
                for element in self._allow_elements:
                    has_allow = element in self._allow_attrs_per_element
                    has_remove = element in self._remove_attrs_per_element
                    if has_allow and has_remove:
                        return False
                    allow = self._allow_attrs_per_element.get(element)
                    if allow is not None and not self._remove_attrs.isdisjoint(allow):
                        return False
                    remove = self._remove_attrs_per_element.get(element)
                    if remove is not None and not self._remove_attrs.isdisjoint(remove):
                        return False
            if self._data_attrs is not None:
                return False
        return True


_BUILTINS = _BuiltinConfig()
