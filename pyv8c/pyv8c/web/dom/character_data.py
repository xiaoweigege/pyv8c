"""Textual node types: ``CharacterData``, ``Text``, ``Comment``, ``DocumentType``."""

from html import escape

from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import MISSING, dom_string, integer, missing_error
from .mixins import _ChildNodeMixin, _NonDocumentTypeChildNodeMixin
from .nodes import Node, _bump_style_version, _record_mutation


#: Elements whose text serializes literally rather than escaped: ``noscript`` (scripting is
#: always on), but not ``textarea``/``title``, which Chrome escapes on the way out.
_LITERAL_TEXT_TAGS = frozenset({"script", "style", "noscript", "xmp", "iframe",
                                "noembed", "noframes", "plaintext"})


@interface('CharacterData', 'Node')
class CharacterData(_ChildNodeMixin, _NonDocumentTypeChildNodeMixin, Node):
    def __init__(self, data='', *_extra, services=None, **kw):
        if data is pyv8.Undefined:
            data = ''
        if data is not pyv8.Undefined:
            data = dom_string(data)
        if services is pyv8.Undefined:
            services = None
        # Ordinary text nodes have no children in the parser's output.
        super().__init__(services=services, node_type=Node.TEXT_NODE, node_name='#text', value=str(data),
                         _defer_children=type(self) is Text, **kw)
    def get_data(self): return self.nodeValue or ""
    def _mutate(self, value, *, adjust_ranges=True):
        previous = self.nodeValue
        new_value = str(value)
        if adjust_ranges:
            from .range import adjust_replace_data
            adjust_replace_data(self, 0, len(previous or ""), len(new_value))
        self.nodeValue = new_value
        self._invalidate_layout()
        _bump_style_version(self)
        if previous != self.nodeValue:
            _record_mutation(self, "characterData", old_value=previous)
    def set_data(self, value):
        self._mutate(value)
    def get_length(self): return len(self.nodeValue or "")
    def fn_substringData(self, offset=MISSING, count=MISSING, *_extra):
        if offset is MISSING:
            raise missing_error('CharacterData', 'substringData', 2, 0, constructor=False)
        if count is MISSING:
            raise missing_error('CharacterData', 'substringData', 2, 1, constructor=False)
        offset = integer(offset)
        count = integer(count)
        start, end = int(offset), int(offset) + int(count)
        return (self.nodeValue or "")[start:end]
    def fn_appendData(self, value=MISSING, *_extra):
        if value is MISSING:
            raise missing_error('CharacterData', 'appendData', 1, 0, constructor=False)
        value = dom_string(value)
        data = self.nodeValue or ""
        from .range import adjust_replace_data
        adjust_replace_data(self, len(data), 0, len(data) + len(str(value)))
        self._mutate(data + str(value), adjust_ranges=False)
    def fn_insertData(self, offset=MISSING, value=MISSING, *_extra):
        if offset is MISSING:
            raise missing_error('CharacterData', 'insertData', 2, 0, constructor=False)
        if value is MISSING:
            raise missing_error('CharacterData', 'insertData', 2, 1, constructor=False)
        offset = integer(offset)
        value = dom_string(value)
        data, start = self.nodeValue or "", int(offset)
        updated = data[:start] + str(value) + data[start:]
        from .range import adjust_replace_data
        adjust_replace_data(self, start, 0, len(updated))
        self._mutate(updated, adjust_ranges=False)
    def fn_deleteData(self, offset=MISSING, count=MISSING, *_extra):
        if offset is MISSING:
            raise missing_error('CharacterData', 'deleteData', 2, 0, constructor=False)
        if count is MISSING:
            raise missing_error('CharacterData', 'deleteData', 2, 1, constructor=False)
        offset = integer(offset)
        count = integer(count)
        data, start = self.nodeValue or "", int(offset)
        removed = data[start:start + int(count)]
        updated = data[:start] + data[start + int(count):]
        from .range import adjust_replace_data
        adjust_replace_data(self, start, len(removed), len(updated))
        self._mutate(updated, adjust_ranges=False)
    def fn_replaceData(self, offset=MISSING, count=MISSING, value=MISSING, *_extra):
        if offset is MISSING:
            raise missing_error('CharacterData', 'replaceData', 3, 0, constructor=False)
        if count is MISSING:
            raise missing_error('CharacterData', 'replaceData', 3, 1, constructor=False)
        if value is MISSING:
            raise missing_error('CharacterData', 'replaceData', 3, 2, constructor=False)
        offset = integer(offset)
        count = integer(count)
        value = dom_string(value)
        data, start = self.nodeValue or "", int(offset)
        removed = data[start:start + int(count)]
        updated = data[:start] + str(value) + data[start + int(count):]
        from .range import adjust_replace_data
        adjust_replace_data(self, start, len(removed), len(updated))
        self._mutate(updated, adjust_ranges=False)
    def _clone_shallow(self):
        # Keep the concrete flavour so clones expose ``data`` and the right node type.
        return type(self)(self.nodeValue or "", services=self._services)
    def get_textContent(self): return self.nodeValue or ""
    def set_textContent(self, value): self.set_data(value)
    def outer_html(self):
        parent = getattr(self, "parentNode", None)
        if str(getattr(parent, "localName", "") or "").lower() in _LITERAL_TEXT_TAGS:
            return self.nodeValue or ""
        return escape(self.nodeValue or "")


@interface('Text', 'CharacterData')
class Text(CharacterData):
    def fn_splitText(self, offset=MISSING, *_extra):
        if offset is MISSING:
            raise missing_error('Text', 'splitText', 1, 0, constructor=False)
        offset = integer(offset)
        data = self.nodeValue or ""
        if offset < 0 or offset > len(data):
            from ..page_errors import dom_exception
            raise dom_exception(
                "IndexSizeError",
                f"Failed to execute 'splitText' on 'Text': The offset {offset} is larger than the Text node's length.")
        tail = data[offset:]
        parent = self.parentNode
        new = Text(tail, services=self._services)
        from .range import adjust_split_text
        adjust_split_text(self, offset, new)
        self._mutate(data[:offset], adjust_ranges=False)
        if parent is not None:
            reference = self.nextSibling
            if reference is not None:
                parent.fn_insertBefore(new, reference)
            else:
                parent.fn_appendChild(new)
        return new


@interface('Comment', 'CharacterData')
class Comment(CharacterData):
    def __init__(self, data='', *_extra, services=None, **kw):
        if data is pyv8.Undefined:
            data = ''
        if data is not pyv8.Undefined:
            data = dom_string(data)
        if services is pyv8.Undefined:
            services = None
        super().__init__(data, services=services, **kw)
        self.nodeType, self.nodeName = (Node.COMMENT_NODE, '#comment')
    def outer_html(self): return "<!--" + (self.nodeValue or "") + "-->"


@interface('DocumentType', 'Node')
class DocumentType(_ChildNodeMixin, Node):
    def __init__(self, name="html", public_id="", system_id="", services=None, **kw):
        super().__init__(services=services, node_type=Node.DOCUMENT_TYPE_NODE, node_name=name, value=None, **kw)
        self._public_id, self._system_id = str(public_id), str(system_id)
    def get_name(self): return self.nodeName
    def get_publicId(self): return self._public_id
    def get_systemId(self): return self._system_id
    def outer_html(self):
        text = "<!DOCTYPE " + self.nodeName
        if self._public_id:
            text += ' PUBLIC "' + self._public_id + '"'
        if self._system_id:
            text += (' "' if self._public_id else ' SYSTEM "') + self._system_id + '"'
        return text + ">"
