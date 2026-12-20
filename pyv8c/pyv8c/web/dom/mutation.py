"""``MutationObserver``: child-list, attribute and character-data records.

Records are queued per observer and delivered as a microtask; ``takeRecords``
empties the queue.  Attribute records come from ``setAttribute`` and friends;
a reflected property that writes the attribute table directly is not observed.
"""

from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import (
    MISSING,
    boolean,
    callback_value,
    dictionary,
    dom_string,
    missing_error,
    sequence,
)
from ..page_errors import PageTypeError

_OBSERVE_PREFIX = "Failed to execute 'observe' on 'MutationObserver': "


@interface('MutationRecord', None)
class MutationRecord:
    def __init__(self, kind="", target=None, added=(), removed=(), previous=None,
                 next_=None, attribute_name=None, old_value=None, **_):
        from .collections import NodeList
        self._type, self._target = kind, target
        self._added = NodeList(values=list(added))
        self._removed = NodeList(values=list(removed))
        self._previous, self._next = previous, next_
        self._attribute_name, self._old_value = attribute_name, old_value

    def get_type(self): return self._type
    def get_target(self): return self._target
    def get_addedNodes(self): return self._added
    def get_removedNodes(self): return self._removed

    def get_previousSibling(self):
        return pyv8.Null if self._previous is None else self._previous

    def get_nextSibling(self):
        return pyv8.Null if self._next is None else self._next

    def get_attributeName(self):
        return pyv8.Null if self._attribute_name is None else self._attribute_name

    def get_attributeNamespace(self): return pyv8.Null

    def get_oldValue(self):
        return pyv8.Null if self._old_value is None else self._old_value


@interface('MutationObserver', None)
class MutationObserver:
    def __init__(self, callback=MISSING, *_extra, **_):
        if callback is MISSING:
            raise missing_error('MutationObserver', 'MutationObserver', 1, 0)
        self._callback = callback_value(callback)
        self._observations = []
        self._pending = []
        self._queued = False
        self._services = None

    @staticmethod
    def _member(settings, name):
        value = settings.get(name, pyv8.Undefined)
        return MISSING if value is pyv8.Undefined else value

    def fn_observe(self, target=MISSING, options=MISSING, *_extra):
        from .nodes import Node
        if target is MISSING:
            raise missing_error('MutationObserver', 'observe', 1, 0, constructor=False)
        if not isinstance(target, Node):
            raise PageTypeError(_OBSERVE_PREFIX + "parameter 1 is not of type 'Node'.")
        settings = dictionary(options) if options is not MISSING else {}
        filter_value = self._member(settings, 'attributeFilter')
        attribute_filter = (sequence(filter_value, dom_string)
                            if filter_value is not MISSING else None)
        old_attribute = self._member(settings, 'attributeOldValue')
        attributes_value = self._member(settings, 'attributes')
        character_data_value = self._member(settings, 'characterData')
        old_character_data = self._member(settings, 'characterDataOldValue')
        child_list_value = self._member(settings, 'childList')
        subtree_value = self._member(settings, 'subtree')

        attributes_present = attributes_value is not MISSING
        attributes = boolean(attributes_value) if attributes_present else False
        character_data_present = character_data_value is not MISSING
        character_data = boolean(character_data_value) if character_data_present else False
        attribute_old_value = (old_attribute is not MISSING and boolean(old_attribute))
        character_data_old_value = (old_character_data is not MISSING
                                    and boolean(old_character_data))
        if attributes_present and not attributes:
            if attribute_old_value:
                raise PageTypeError(
                    _OBSERVE_PREFIX + "The options object may only set 'attributeOldValue'"
                    " to true when 'attributes' is true or not present.")
            if attribute_filter is not None:
                raise PageTypeError(
                    _OBSERVE_PREFIX + "The options object may only set 'attributeFilter'"
                    " when 'attributes' is true or not present.")
        if character_data_present and not character_data and character_data_old_value:
            raise PageTypeError(
                _OBSERVE_PREFIX + "The options object may only set 'characterDataOldValue'"
                " to true when 'characterData' is true or not present.")
        if old_attribute is not MISSING or filter_value is not MISSING:
            attributes = True
        if old_character_data is not MISSING:
            character_data = True
        child_list = boolean(child_list_value) if child_list_value is not MISSING else False
        subtree = boolean(subtree_value) if subtree_value is not MISSING else False
        if not (child_list or attributes or character_data):
            raise PageTypeError(
                _OBSERVE_PREFIX + "The options object must set at least one of 'attributes',"
                " 'characterData', or 'childList' to true.")

        filter_set = None if attribute_filter is None else frozenset(
            str(name) for name in attribute_filter)
        self._observations = [item for item in self._observations
                              if item['target'] is not target]
        self._observations.append({
            'target': target, 'childList': child_list, 'attributes': attributes,
            'characterData': character_data, 'subtree': subtree,
            'attributeOldValue': attribute_old_value, 'attributeFilter': filter_set,
            'characterDataOldValue': character_data_old_value,
        })
        observe_document(target, self)

    def fn_disconnect(self, *_extra):
        self._observations.clear()
        self._pending.clear()

    def fn_takeRecords(self, *_extra):
        records, self._pending = self._pending, []
        return records

    def _record(self, kind, target, old_value, details):
        self._pending.append(MutationRecord(
            kind, target, added=details.get('added', ()),
            removed=details.get('removed', ()), previous=details.get('previous'),
            next_=details.get('next_'), attribute_name=details.get('attribute_name'),
            old_value=old_value))
        if self._queued or self._services is None:
            return
        self._queued = True
        self._services.realm_services.enqueue_microtask(self._deliver)

    def _deliver(self):
        self._queued = False
        records, self._pending = self._pending, []
        if records:
            self._callback(records, self)


def observe_document(node, observer):
    """Register *observer* with the document *node* belongs to."""
    document = getattr(node, "ownerDocument", None) or node
    watchers = getattr(document, "_mutation_observers", None)
    if watchers is None:
        watchers = document._mutation_observers = []
    if observer not in watchers:
        watchers.append(observer)
    if observer._services is None:
        observer._services = getattr(node, "_services", None)


def _interested(observer, kind, target, details):
    """Whether *observer* asked for this change, and the old value it wants."""
    old_value = None
    for observation in observer._observations:
        node = observation['target']
        if node is not target and not (observation['subtree']
                                       and node.fn_contains(target)):
            continue
        if kind == "attributes":
            if not observation['attributes']:
                continue
            allowed = observation['attributeFilter']
            if allowed is not None and details.get('attribute_name') not in allowed:
                continue
            if observation['attributeOldValue']:
                old_value = details.get('old_value')
        elif kind == "characterData":
            if not observation['characterData']:
                continue
            if observation['characterDataOldValue']:
                old_value = details.get('old_value')
        elif not observation['childList']:
            continue
        return True, old_value
    return False, None


def record_mutation(target, kind, **details):
    """Hand one change to every observer watching *target*."""
    document = getattr(target, "ownerDocument", None) or target
    watchers = getattr(document, "_mutation_observers", None)
    if not watchers:
        return
    for observer in tuple(watchers):
        if not observer._observations:
            continue
        wanted, old_value = _interested(observer, kind, target, details)
        if wanted:
            observer._record(kind, target, old_value, details)


__all__ = ["MutationObserver", "MutationRecord", "record_mutation"]
