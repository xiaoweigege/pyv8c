import re
from html import unescape
from html.parser import HTMLParser

from ..dom.character_data import Comment, Text
from ..dom.element import Element
from ..dom.nodes import _bump_style_version
from ..dom.utils import MATHML_NAMESPACE, SVG_NAMESPACE, XHTML_NAMESPACE
from .document_elements import HTMLTemplateElement
from .construction import build_batch, build_fragment, build_fragment_batch, fragment_classes


_DOCTYPE = re.compile(
    r"""^(?P<name>\S+)"""
    r"""(?:\s+(?P<kind>PUBLIC|SYSTEM)\s+(?P<first>"[^"]*"|'[^']*')"""
    r"""(?:\s+(?P<second>"[^"]*"|'[^']*'))?)?""",
    re.I,
)


def _document_type(decl, services):
    """Build the DocumentType a doctype declaration names, ids included."""
    from ..dom.character_data import DocumentType
    parts = str(decl).split(None, 1)
    declaration = parts[1].strip() if len(parts) > 1 else ""
    match = _DOCTYPE.match(declaration)
    if match is None:
        return DocumentType(name="", services=services)
    public_id = system_id = ""
    kind = match.group("kind")
    if kind:
        def quoted(value):
            return value[1:-1] if value else ""
        first = quoted(match.group("first"))
        if kind.upper() == "PUBLIC":
            public_id = first
            system_id = quoted(match.group("second"))
        else:
            system_id = first
    return DocumentType(name=match.group("name").lower(), public_id=public_id,
                        system_id=system_id, services=services)


def _append_node(parent, node):
    """Insert a parser-built node, merging adjacent text as HTML parsing does."""
    if isinstance(node, Text):
        children = getattr(parent, "_children", ())
        last = children[-1] if children else None
        if isinstance(last, Text):
            last.nodeValue = (last.nodeValue or "") + (node.nodeValue or "")
            _bump_style_version(last)
            parent._invalidate_tree()
            return
    parent.append_child(node)


class _TreeBuilderMixin:
    """Node-tree construction shared by the two DOM parser front-ends.

    :class:`DOMParser` streams from :mod:`html.parser`; :class:`IncrementalDOMParser`
    replays a token list so it can suspend on a parser-blocking script.  Both build
    the same tree, so the shared rules (auto-closing, attribute normalization, inline
    handlers, raw-text elements, the end-tag algorithm) live here once.
    """

    void = frozenset({"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"})
    #: A start tag closes the open elements named in its set, which is what lets the end tags
    #: browsers tolerate be left out.
    auto_close = {
        "li": {"li", "p"}, "dt": {"dt", "dd", "p"}, "dd": {"dt", "dd", "p"},
        **{tag: {"p"} for tag in (
            "address", "article", "aside", "blockquote", "details", "div", "dl",
            "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3",
            "h4", "h5", "h6", "header", "hgroup", "hr", "main", "menu", "nav", "ol",
            "p", "pre", "section", "table", "ul")},
        "tr": {"tr", "td", "th"}, "td": {"td", "th"}, "th": {"td", "th"},
    }
    #: Tags whose character data is raw text: the rest of the content is taken verbatim.
    #: ``noscript`` is in here because scripting is always on, and with scripting on a
    #: browser keeps its content as one text node instead of parsing it.
    raw_text_tags = {"script", "style", "textarea", "title", "noscript"}
    #: RCDATA elements decode character references in their raw text; the others do not.
    rcdata_tags = frozenset({"textarea", "title"})

    #: Tags a browser puts in the head while it is still building one.
    head_tags = frozenset({
        "base", "basefont", "bgsound", "link", "meta", "title", "noscript",
        "noframes", "style", "template", "script",
    })

    def _append(self, node):
        """Put *node* where the parse belongs: a fragment's innermost element."""
        _append_node(self.target, node)

    @property
    def current(self): return self.stack[-1]
    @property
    def target(self):
        # ``<template>`` builds its own content fragment instead of itself.
        return self.current.content if isinstance(self.current, HTMLTemplateElement) else self.current

    @classmethod
    def _is_raw_text_container(cls, node):
        return getattr(node, "localName", "") in cls.raw_text_tags

    def _pop_auto_closing(self, tag):
        closers = self.auto_close.get(tag)
        if closers is None:
            return
        # The parsing-context root (stack[0]) is never auto-closed: for a fragment it
        # is the innerHTML/outerHTML context element, already closed outside the fragment.
        # A list item can sit inside a p, so one start tag may close more than one.
        while (len(self.stack) > 1 and isinstance(self.current, Element)
               and self.current.localName in closers):
            self.stack.pop()

    #: Start tags that end an open table caption, as HTML's "in caption" mode does.
    caption_end = frozenset({
        "caption", "col", "colgroup", "tbody", "td", "tfoot", "th", "thead", "tr",
    })

    #: Table-structure start tags are parse errors ignored in the "in body" mode.
    table_only_tags = frozenset({
        "caption", "col", "colgroup", "tbody", "td", "tfoot", "th", "thead", "tr",
    })
    table_context_tags = frozenset({"table", "tbody", "thead", "tfoot", "tr", "colgroup"})

    def _ignores_table_tag(self, tag):
        if tag not in self.table_only_tags:
            return False
        return not any(isinstance(node, Element) and node.localName in self.table_context_tags
                       for node in self.stack)

    def _table_wrappers(self, tag):
        """Insert the implicit table containers HTML gives a table's loose children."""
        if tag in self.caption_end:
            while (len(self.stack) > 1 and isinstance(self.current, Element)
                   and self.current.localName == "caption"):
                self.stack.pop()
        current = self.current
        name = getattr(current, "localName", "")
        if (not isinstance(current, Element)
                or getattr(current, "_namespace", None) not in (None, XHTML_NAMESPACE)):
            return
        if name == "table":
            if tag == "tr":
                self.stack.append(self._create_element("tbody", []))
            elif tag in ("td", "th"):
                self.stack.append(self._create_element("tbody", []))
                self.stack.append(self._create_element("tr", []))
            elif tag == "col":
                self.stack.append(self._create_element("colgroup", []))
        elif name in ("tbody", "thead", "tfoot") and tag in ("td", "th"):
            self.stack.append(self._create_element("tr", []))

    def _create_element(self, tag, attrs):
        """Build the element for ``tag``, install inline handlers and attach it."""
        current = self.current
        space = getattr(current, '_namespace', None)
        name = getattr(current, 'localName', '')
        integration = (space == MATHML_NAMESPACE and (
            name in ('mi', 'mo', 'mn', 'ms', 'mtext') and tag not in ('mglyph', 'malignmark')
            or name == 'annotation-xml' and str(current.attributes.get('encoding', '')).lower()
            in ('text/html', 'application/xhtml+xml')))
        if tag == 'math' and (space != MATHML_NAMESPACE or integration):
            namespace = MATHML_NAMESPACE
        elif tag == 'svg':
            namespace = SVG_NAMESPACE
        elif space == MATHML_NAMESPACE and not integration:
            namespace = SVG_NAMESPACE if tag == 'svg' else MATHML_NAMESPACE
        elif space == SVG_NAMESPACE and name not in ('foreignobject', 'desc', 'title'):
            namespace = SVG_NAMESPACE
        else:
            namespace = None
        attributes = {name.lower(): (value or "") for name, value in attrs}
        if namespace is None:
            node = self.services.document_services.element_class(tag)(
                tag, services=self.services, attributes=attributes)
        else:
            document = self.services.document_services.document
            node = document._new_element_ns(namespace, None, tag, tag)
            node.attributes.update(attributes)
        node._raw_text = ""
        # Marks the parser as the builder: a page-inserted node is adopted by the
        # document's own hooks instead of the parser's.
        node._parser_created = True
        for name, value in attrs:
            name = str(name).lower()
            if name.startswith("on"):
                self.services.document_services.install_inline_handler(node, name, value or "")
        self._append(node)
        return node

    def _close_element(self, tag):
        """Run the end-tag algorithm for ``tag``; True when a node matched."""
        for index in range(len(self.stack) - 1, 0, -1):
            node = self.stack[index]
            if not isinstance(node, Element) or node.localName != tag:
                continue
            source = getattr(node, "_raw_text", "")
            if tag == "script":
                self.services.document_services.parser_script_complete(node, source)
            if source and (tag == "script" or tag in self.raw_text_tags):
                node.append_child(Text(source, services=self.services))
                if tag != "script":
                    # Drop the parse-time copy now the text lives in the tree; scripts
                    # keep theirs, since re-inserting one re-runs that source.
                    node._raw_text = ""
            del self.stack[index:]
            return True
        return False


class DOMParser(_TreeBuilderMixin, HTMLParser):
    """Streaming parser for ``innerHTML``/``outerHTML`` fragments."""

    def __init__(self, services, root, context=None):
        super().__init__(convert_charrefs=False)
        self.services = services
        self._output = root if context is not None else None
        self.stack = [context if context is not None else root]

    @property
    def target(self):
        if self._output is not None and len(self.stack) == 1:
            return self._output
        return super().target

    def handle_starttag(self, tag, attrs):
        tag = tag.lower()
        if self._ignores_table_tag(tag):
            return
        self._pop_auto_closing(tag)
        self._table_wrappers(tag)
        node = self._create_element(tag, attrs)
        if tag not in self.raw_text_tags and (tag != "iframe" or node.isConnected):
            self.services.resource_services.discover_element_resource(node)
        if tag not in self.void: self.stack.append(node)

    def handle_startendtag(self, tag, attrs): self.handle_starttag(tag, attrs); self.handle_endtag(tag)
    def handle_endtag(self, tag): self._close_element(tag.lower())
    def handle_data(self, data):
        if not data: return
        if self._is_raw_text_container(self.current):
            self.current._raw_text = getattr(self.current, "_raw_text", "") + data
            _bump_style_version(self.current)
            return
        self._append(Text(data, services=self.services))
    def handle_entityref(self, name): self.handle_data(unescape("&" + name + ";"))
    def handle_charref(self, name): self.handle_data(unescape("&#" + name + ";"))
    def handle_comment(self, data): self._append(Comment(data, services=self.services))
    def handle_decl(self, decl):
        if decl.lower().startswith("doctype"):
            self._append(_document_type(decl, self.services))


class _BatchFragmentParser(DOMParser):
    """Build ordinary fragment runs using native or HTMLParser tokens."""

    def __init__(self, services, root, classes):
        super().__init__(services, root)
        self.classes = classes
        self.tokens = []
        self.index = 0

    def _native_prefix(self, html):
        """Consume native batches and return any suffix for HTMLParser."""
        offset = 0
        while True:
            progress = build_fragment(self, html, offset)
            if progress is None:
                break
            offset, fallback, tree_boundary = progress
            if offset < 0:
                return None
            if fallback:
                if tree_boundary:
                    self.classes = None
                break
        # Offsets refer to the UTF-8 buffer, including any multibyte text or
        # attribute values in the prefix that was just published.
        return html if not offset else str.encode(html, 'utf-8')[offset:].decode('utf-8')

    def _queue(self, kind, data):
        self.tokens.append((kind, data))
        if len(self.tokens) == 1024:
            self.flush()

    def flush(self):
        if not self.tokens:
            return
        tokens, self.tokens = self.tokens, []
        self.index = 0
        end = build_fragment_batch(self, tokens, self.classes)
        if end == len(tokens):
            return
        # A native guard stopped before an observable callback. Replay the
        # unconsumed suffix and continue streaming through the ordinary parser.
        self.classes = None
        for kind, data in tokens[end:]:
            if kind == "start":
                tag, attrs, _ = data
                super().handle_starttag(tag, attrs)
            elif kind == "end":
                super().handle_endtag(data)
            else:
                super().handle_data(data)

    def _stop_batching(self):
        self.flush()
        self.classes = None

    def handle_starttag(self, tag, attrs):
        if self.classes is not None and tag in self.classes:
            self._queue("start", (tag, attrs, False))
        else:
            self._stop_batching()
            super().handle_starttag(tag, attrs)

    def handle_endtag(self, tag):
        if self.classes is not None and tag in self.classes:
            self._queue("end", tag)
        else:
            self._stop_batching()
            super().handle_endtag(tag)

    def handle_data(self, data):
        if self.classes is None:
            super().handle_data(data)
        elif data:
            self._queue("data", data)

    def handle_comment(self, data):
        self._stop_batching()
        super().handle_comment(data)

    def handle_decl(self, decl):
        self._stop_batching()
        super().handle_decl(decl)


_DOCTYPE_START = re.compile(r"<!doctype\b", re.I)
_END_TAG = re.compile(r"</\s*([A-Za-z][\w:-]*)[^>]*>")
_START_TAG = re.compile(r"<([A-Za-z][\w:-]*)")
_RAW_END = {tag: re.compile(r"</\s*" + re.escape(tag) + r"\s*>", re.I)
            for tag in _TreeBuilderMixin.raw_text_tags}


def _iter_tokens(source):
    """Yield tokens with start-tag attributes decoded once, without suffix copies.

    Each token carries a third value: its 1-based source line. For a start tag
    that is the line its content begins on, which is where an inline script's
    V8 line numbering starts.
    """
    pos, size, raw = 0, len(source), None
    line, line_pos = 1, 0

    def line_at(end):
        nonlocal line, line_pos
        if end > line_pos:
            line += source.count("\n", line_pos, end)
            line_pos = end
        return line

    # Use HTMLParser's tolerant attribute tokenizer. A quote
    # inside an attribute name or an unquoted value does not open a quoted
    # value; toggling on every quote can swallow subsequent scripts and tags.
    tag_tokenizer = _StartTagTokenizer()
    tag_tokenizer.rawdata = source
    while pos < size:
        if raw:
            match = _RAW_END[raw].search(source, pos)
            if not match:
                yield ("data", source[pos:], line_at(pos)); return
            end = match.start()
            if end > pos: yield ("data", source[pos:end], line_at(pos))
            yield ("end", raw, line_at(end)); pos = match.end(); raw = None; continue
        if source.startswith("<!--", pos):
            end = source.find("-->", pos + 4)
            if end < 0: yield ("comment", source[pos + 4:], line_at(pos)); return
            yield ("comment", source[pos + 4:end], line_at(pos)); pos = end + 3; continue
        if source[pos] != "<":
            end = source.find("<", pos)
            end = size if end < 0 else end
            yield ("data", source[pos:end], line_at(pos)); pos = end; continue
        if _DOCTYPE_START.match(source, pos):
            end = source.find(">", pos + 2)
            if end < 0: yield ("data", source[pos:], line_at(pos)); return
            yield ("decl", source[pos + 2:end], line_at(pos)); pos = end + 1; continue
        close = _END_TAG.match(source, pos)
        if close:
            yield ("end", close.group(1), line_at(pos)); pos = close.end(); continue
        opening = _START_TAG.match(source, pos)
        if not opening:
            yield ("data", "<", line_at(pos)); pos += 1; continue
        tag_tokenizer.tag = None
        tag_tokenizer.attrs = []
        end = tag_tokenizer.parse_starttag(pos)
        if end < 0: yield ("data", source[pos:], line_at(pos)); return
        closed = source[end - 2:end] == '/>'
        tag = opening.group(1).lower()
        yield ("start", (tag_tokenizer.tag, tag_tokenizer.attrs, closed), line_at(end)); pos = end
        if tag in _TreeBuilderMixin.raw_text_tags and not closed: raw = tag


class _StartTagTokenizer(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=False); self.tag = None; self.attrs = []
    def handle_starttag(self, tag, attrs): self.tag, self.attrs = tag.lower(), attrs
    def handle_startendtag(self, tag, attrs): self.handle_starttag(tag, attrs)


class IncrementalDOMParser(_TreeBuilderMixin):
    """Resumable parser used for parser-blocking script execution."""

    def __init__(self, services, root, source, active=True):
        self.services, self.root = services, root
        #: A parse outside a browsing context (``DOMParser``) runs no script and
        #: fetches nothing, which is how Chrome reads one.
        self.active = active
        items = list(_iter_tokens(str(source)))
        self.tokens = [(kind, value) for kind, value, _line in items]
        self.token_lines = [line for _kind, _value, line in items]
        self.index, self.stack, self.done = 0, [root], False
        #: A document parse builds html/head/body as it reads; a fragment parse has no modes.
        self.building = getattr(root, "nodeType", None) == 9
        self.mode = "before-html" if self.building else None
        self._after_html = False
        self.html = self.head = self.body = None

    def _depth(self):
        """The stack depth at which the current mode is placing a node."""
        if self.mode == "before-html":
            return 1
        if self.mode in ("before-head", "after-head"):
            return 2
        return 3

    def _enter(self):
        """Point the stack at this mode's container, unless something is open."""
        if len(self.stack) > self._depth():
            return
        if self.mode in ("in-body", "after-body") and self.body is not None:
            self.stack = [self.root, self.html, self.body]
        elif self.mode == "in-head" and self.head is not None:
            self.stack = [self.root, self.html, self.head]
        elif self.html is not None:
            self.stack = [self.root, self.html]
        else:
            self.stack = [self.root]

    def _append(self, node):
        if not self.building or len(self.stack) > self._depth():
            _append_node(self.target, node)
            return
        self._place(node)

    def _make(self, parent, tag):
        node = self.services.document_services.element_class(tag)(
            tag, services=self.services, attributes={},
        )
        parent.append_child(node)
        return node

    def _place(self, node):
        """Where a top-level node goes: what a browser's insertion modes put there."""
        kind, name = getattr(node, "nodeType", None), getattr(node, "localName", None)
        text = str(node.nodeValue or "") if kind == 3 else None
        if kind == 8 and self.building and self.mode == "after-body":
            # HTML insertion modes: a comment after </body> belongs to html,
            # and one after </html> is a child of the document, not the body.
            if self._after_html:
                self.root.append_child(node)
            elif self.html is not None:
                self.html.append_child(node)
            else:
                self.root.append_child(node)
            return
        if kind in (8, 10):                     # a comment or a doctype
            self._enter()
            self.target.append_child(node)
            return
        if text is not None and not text.strip():
            if self.mode in ("before-html", "before-head"):
                return                          # whitespace before the head is dropped
            if self.mode == "in-head":
                self._enter()
                _append_node(self.target, node)
                return
            if self.mode == "after-head":
                self.stack = [self.root, self.html]
                _append_node(self.html, node)
                return
        if name == "html":
            if self.html is not None:
                return                          # a second root is ignored
            self.stack = [self.root]
            self.root.append_child(node)
            self.html, self.mode = node, "before-head"
            return
        if name == "head":
            if self.head is not None:
                return
            self._open_html()
            self.stack = [self.root, self.html]
            self.html.append_child(node)
            self.head, self.mode = node, "in-head"
            return
        if name == "body":
            if self.body is not None:
                return
            self._open_head()
            self.stack = [self.root, self.html]
            self.html.append_child(node)
            self.body, self.mode = node, "in-body"
            return
        if name in self.head_tags and self.mode in (
                "before-html", "before-head", "in-head", "after-head"):
            self._open_head()
            self.stack = [self.root, self.html, self.head]
            self.head.append_child(node)
            return
        self._open_body()
        self.stack = [self.root, self.html, self.body]
        _append_node(self.body, node)

    def _open_html(self):
        if self.html is None:
            self.html = self._make(self.root, "html")
        if self.mode == "before-html":
            self.mode = "before-head"

    def _open_head(self):
        self._open_html()
        if self.head is None:
            self.head = self._make(self.html, "head")
        self.mode = "in-head"

    def _open_body(self):
        self._open_head()
        if self.body is None:
            self.body = self._make(self.html, "body")
        self.mode = "in-body"

    def _start(self, token, line=None):
        tag, attrs, closed = token
        if not tag: return
        if self._ignores_table_tag(tag):
            return
        self._pop_auto_closing(tag)
        self._table_wrappers(tag)
        node = self._create_element(tag, attrs)
        if tag == "script":
            # Chrome reports inline script stack lines against the document.
            node._script_line_offset = max(0, int(line or 1) - 1)
        if self.active:
            if (tag == 'meta' and self.building and self.mode == 'in-head' and
                    str(node.attributes.get('http-equiv', '')).lower() == 'content-security-policy'):
                self.services.document_services.add_content_security_policy(
                    node.attributes.get('content', ''))
            if tag == "script": self.services.document_services.parser_script_start(node)
            elif tag not in self.raw_text_tags: self.services.resource_services.discover_element_resource(node)
        # An ignored duplicate (a second html/head/body) never reached the tree.
        if tag not in self.void and not closed and node.parentNode is not None:
            self.stack.append(node)

    def _end(self, tag):
        tag = str(tag).lower()
        self._close_element(tag)
        if not self.building:
            return
        if tag == "head" and self.head is not None and self.mode == "in-head":
            self.mode = "after-head"
        elif tag == "body" and self.body is not None:
            # Content after ``</body>`` still goes into the body, per the insertion modes.
            self.mode = "after-body"
        elif tag == "html" and self.html is not None:
            self.mode = "after-body"
            self._after_html = True

    def write_markup(self, markup):
        """Splice written markup into the input stream (``document.write``): the tokens
        go in front of the unconsumed ones, so written nodes are created exactly like
        the surrounding document (a written ``<script>`` still blocks the parser)."""
        text = str(markup)
        if not text or self.done:
            return False
        items = list(_iter_tokens(text))
        self.tokens[self.index:self.index] = [(kind, value) for kind, value, _line in items]
        self.token_lines[self.index:self.index] = [line for _kind, _value, line in items]
        return True

    def run(self):
        if self.done:
            return True
        while self.index < len(self.tokens):
            start = self.index
            end = build_batch(self)
            if end != start:
                self.index = end
                if self.services.document_services.parser_is_blocked(): return False
                continue
            kind, value = self.tokens[self.index]
            line = self.token_lines[self.index]
            self.tokens[self.index] = None
            self.index += 1
            if self.building:
                self._enter()
            if kind == "start": self._start(value, line)
            elif kind == "end": self._end(value)
            elif kind == "data":
                if self._is_raw_text_container(self.current):
                    text = unescape(value) if self.current.localName in self.rcdata_tags else value
                    self.current._raw_text = getattr(self.current, "_raw_text", "") + text
                    _bump_style_version(self.current)
                else: self._append(Text(unescape(value), services=self.services))
            elif kind == "comment": self._append(Comment(value, services=self.services))
            elif kind == "decl":
                self._append(_document_type(value, self.services))
            if self.services.document_services.parser_is_blocked(): return False
        if self.building:
            # A document whose markup placed nothing still gets the skeleton, as the last step.
            self._open_body()
        self.done = True
        self.tokens.clear()
        self.token_lines.clear()
        self.index = 0
        return True


_TABLE_CONTEXTS = frozenset({"table", "tbody", "thead", "tfoot", "tr", "colgroup"})


def parse_fragment(html, services, parent, context=None):
    # Small fragments do not amortize the capability and class checks.
    root = parent if context is None else context
    table_context = getattr(root, "localName", None) in _TABLE_CONTEXTS
    classes = (fragment_classes(parent, services)
               if len(html) >= 4096 and context is None and not table_context else None)
    if classes:
        parser = _BatchFragmentParser(services, parent, classes)
        remainder = parser._native_prefix(html)
        if remainder is None:
            return parent
        try:
            parser.feed(remainder)
            parser.close()
        finally:
            parser.flush()
    else:
        parser = DOMParser(services, parent, context=context)
        parser.feed(html)
        parser.close()
    return parent
