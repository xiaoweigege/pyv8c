"""Flat tree: slot assignment and rendered-tree membership.

Chrome resolves styles and lays out only the flat tree. A shadow host renders its
shadow tree instead of its light children; light children join through slots.
"""

from .utils import XHTML_NAMESPACE


def _is_slot(node):
    return (getattr(node, "nodeType", 0) == 1
            and getattr(node, "localName", "") == "slot"
            and getattr(node, "_namespace", None) == XHTML_NAMESPACE)


def _slot_name(slot):
    return str(getattr(slot, "attributes", {}).get("name", ""))


def _shadow_root(host):
    root = getattr(host, "_shadow_root", None)
    return root if getattr(root, "_host", None) is host else None


def _slots_in(root):
    """Slot elements in *root*'s tree, in tree order, without entering shadow trees."""
    slots = []
    stack = list(reversed(getattr(root, "_children", ())))
    while stack:
        node = stack.pop()
        if _is_slot(node):
            slots.append(node)
        stack.extend(reversed(getattr(node, "_children", ())))
    return slots


def _assigned_by_host(host):
    """Map each slot of *host*'s shadow tree to the light children it takes."""
    root = _shadow_root(host)
    if root is None:
        return {}
    first = {}
    for slot in _slots_in(root):
        first.setdefault(_slot_name(slot), slot)
    assigned = {}
    for child in getattr(host, "_children", ()):
        node_type = getattr(child, "nodeType", 0)
        if node_type == 3:
            name = ""
        elif node_type == 1:
            name = str(child.attributes.get("slot", ""))
        else:
            continue
        slot = first.get(name)
        if slot is not None:
            assigned.setdefault(slot, []).append(child)
    return assigned


def assigned_nodes(slot):
    """The nodes *slot* takes from its host's light children, in tree order."""
    if not _is_slot(slot):
        return ()
    root = slot.root_node()
    host = getattr(root, "_host", None)
    if host is None or _shadow_root(host) is not root:
        return ()
    return tuple(_assigned_by_host(host).get(slot, ()))


def assigned_slot(node):
    """The slot that takes *node*, or ``None`` when its host does not render it."""
    parent = getattr(node, "parentNode", None)
    root = _shadow_root(parent) if parent is not None else None
    if root is None:
        return None
    node_type = getattr(node, "nodeType", 0)
    if node_type == 3:
        name = ""
    elif node_type == 1:
        name = str(node.attributes.get("slot", ""))
    else:
        return None
    for slot in _slots_in(root):
        if _slot_name(slot) == name:
            return slot
    return None


def flatten_assigned(nodes):
    """Assigned nodes with slots that live in a shadow tree replaced by their own."""
    result = []
    stack = list(reversed(nodes))
    while stack:
        node = stack.pop()
        root = node.root_node() if _is_slot(node) else None
        if root is not None and getattr(root, "_host", None) is not None:
            assigned = assigned_nodes(node)
            if assigned:
                stack.extend(reversed(assigned))
                continue
        result.append(node)
    return result


def _raw_children(node):
    if _is_slot(node):
        assigned = assigned_nodes(node)
        if assigned:
            return list(assigned)
    root = _shadow_root(node)
    if root is not None:
        return list(getattr(root, "_children", ()))
    return list(getattr(node, "_children", ()))


def flat_children(node):
    """The children *node* renders: shadow tree children, with slots flattened."""
    result = []
    stack = list(reversed(_raw_children(node)))
    while stack:
        child = stack.pop()
        if _is_slot(child):
            stack.extend(reversed(_raw_children(child)))
        else:
            result.append(child)
    return result


def flat_parent(node):
    """The parent *node* has in the flat tree, or ``None`` when it is not rendered."""
    parent = getattr(node, "parentNode", None)
    if parent is None:
        return None
    node_type = getattr(parent, "nodeType", 0)
    if node_type == 9:
        return parent
    if node_type == 11 and getattr(parent, "_host", None) is not None:
        return parent._host
    if node_type != 1:
        return None
    if _is_slot(parent) and assigned_nodes(parent):
        return None
    if _shadow_root(parent) is not None:
        return assigned_slot(node)
    return parent


def element_parent(node):
    """The flat-tree parent when it is an element, which is what styles inherit from."""
    parent = flat_parent(node)
    return parent if getattr(parent, "nodeType", 0) == 1 else None


def in_flat_tree(node):
    """Whether *node* belongs to the flat tree of its document."""
    current = node
    while current is not None:
        if getattr(current, "nodeType", 0) == 9:
            return True
        current = flat_parent(current)
    return False
