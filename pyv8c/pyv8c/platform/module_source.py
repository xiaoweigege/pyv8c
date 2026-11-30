"""Turn a module source into one classic script.

V8's extension runs classic scripts. A module is wrapped only when it has a
static import, an export, or ``import.meta``. The wrapper publishes exports on
the caller-supplied namespace and reads imports through ``with`` getters that
live outside that object, so a global lexical fallback does not recurse.
Exported function declarations are published before dependencies run.
``const``, ``let`` and ``class`` exports stay after the body.
"""

import json


_RESERVED = frozenset({
    "await", "break", "case", "catch", "class", "const", "continue", "debugger",
    "default", "delete", "do", "else", "enum", "export", "extends", "false",
    "finally", "for", "function", "if", "implements", "import", "in",
    "instanceof", "interface", "let", "new", "null", "package", "private",
    "protected", "public", "return", "static", "super", "switch", "this",
    "throw", "true", "try", "typeof", "var", "void", "while", "with", "yield",
})

_EXPR_KEYWORDS = frozenset({
    "await", "case", "delete", "extends", "new", "return", "throw", "typeof",
    "void", "yield",
})
_BLOCK_KEYWORDS = frozenset({"do", "else", "finally", "try"})
_PRIMARY_KEYWORDS = frozenset({"false", "null", "super", "this", "true"})


def _ident_start(char):
    return char == "$" or char == "_" or char.isalpha()


def _ident_char(char):
    return char == "$" or char == "_" or char.isalnum()


def _is_identifier(name):
    return bool(name) and _ident_start(name[0]) and all(_ident_char(char) for char in name[1:])


def _fallback_name(name):
    """Global lexical name a missing export may still resolve, or None."""
    if _is_identifier(name) and name not in _RESERVED:
        return name
    return None


class ImportBinding:
    __slots__ = ("local", "exported", "specifier", "namespace")

    def __init__(self, local, exported, specifier, namespace=False):
        self.local = local
        self.exported = exported
        self.specifier = specifier
        self.namespace = namespace


class ParsedModule:
    __slots__ = (
        "body", "needs_wrap", "dependency_specifiers", "imports",
        "local_exports", "reexports", "star_exports", "hoisted_functions",
        "_module_url",
    )

    def __init__(self, body, needs_wrap, dependency_specifiers, imports,
                 local_exports, reexports, star_exports, hoisted_functions=None):
        self.body = body
        self.needs_wrap = needs_wrap
        self.dependency_specifiers = dependency_specifiers
        self.imports = imports
        self.local_exports = local_exports
        self.reexports = reexports
        self.star_exports = star_exports
        self.hoisted_functions = [] if hoisted_functions is None else hoisted_functions
        self._module_url = ""

    def render(self, specifier_urls):
        if not self.needs_wrap:
            return self.body
        hoisted = set(self.hoisted_functions)
        early = [(local, exported) for local, exported in self.local_exports if local in hoisted]
        late = [(local, exported) for local, exported in self.local_exports if local not in hoisted]
        getters = "".join(_import_getter(binding, specifier_urls) for binding in self.imports)
        early_exports = "".join(_local_export(local, exported) for local, exported in early)
        late_exports = "".join(_local_export(local, exported) for local, exported in late)
        reexports = "".join(
            _reexport_getter(specifier, imported, exported, specifier_urls)
            for specifier, imported, exported in self.reexports
        )
        stars = "".join(_star_export(specifier, specifier_urls) for specifier in self.star_exports)
        return (
            "(function(__pyv8_exports){"
            "var __pyv8_getters=Object.create(null);"
            + getters
            + "with(__pyv8_getters){(function(){'use strict';"
            + early_exports
            + "__pyv8_run_module_deps();"
            + self.body
            + "\n"
            + late_exports
            + "}).call(void 0);}"
            + reexports
            + stars
            + "})(__pyv8_module_ns["
            + json.dumps(self._module_url)
            + "]);"
        )


def _import_getter(binding, specifier_urls):
    url = json.dumps(specifier_urls[binding.specifier])
    local = json.dumps(binding.local)
    if binding.namespace:
        getter = "return __pyv8_module_ns[" + url + "];"
    else:
        exported = json.dumps(binding.exported)
        fallback = _fallback_name(binding.exported)
        if fallback is None:
            tail = "return void 0;"
        else:
            tail = "return typeof " + fallback + '!=="undefined"?' + fallback + ":void 0;"
        getter = (
            "var ns=__pyv8_module_ns[" + url + "];"
            "if(ns!=null&&Object.prototype.hasOwnProperty.call(ns," + exported + "))"
            "return ns[" + exported + "];" + tail
        )
    return (
        "Object.defineProperty(__pyv8_getters," + local
        + ",{configurable:true,get:function(){" + getter + "}});"
    )


def _local_export(local, exported):
    value = "__pyv8_default" if local == "default" else local
    return (
        "Object.defineProperty(__pyv8_exports," + json.dumps(exported)
        + ",{enumerable:true,configurable:true,get:function(){return " + value + ";}});"
    )


def _reexport_getter(specifier, imported, exported, specifier_urls):
    url = json.dumps(specifier_urls[specifier])
    if imported is None:
        getter = "return __pyv8_module_ns[" + url + "];"
    else:
        name = json.dumps(imported)
        getter = (
            "var ns=__pyv8_module_ns[" + url + "];"
            "return ns==null?void 0:ns[" + name + "];"
        )
    return (
        "Object.defineProperty(__pyv8_exports," + json.dumps(exported)
        + ",{enumerable:true,configurable:true,get:function(){" + getter + "}});"
    )


def _star_export(specifier, specifier_urls):
    url = json.dumps(specifier_urls[specifier])
    return (
        "(function(){var ns=__pyv8_module_ns[" + url + "];if(ns==null)return;"
        "var names=Object.keys(ns);for(var i=0;i<names.length;i++){var name=names[i];"
        'if(name==="default")continue;'
        "if(Object.prototype.hasOwnProperty.call(__pyv8_exports,name))continue;"
        "Object.defineProperty(__pyv8_exports,name,{enumerable:true,configurable:true,"
        "get:(function(n){return function(){return __pyv8_module_ns[" + url + "][n];};})(name)});"
        "}})();"
    )


def parse_module(source, module_url):
    """Parse *source* as a module whose ``import.meta.url`` is *module_url*."""
    prefix = ""
    body = source
    if body.startswith("#!"):
        newline = body.find("\n")
        if newline < 0:
            parsed = ParsedModule(source, False, [], [], [], [], [])
            parsed._module_url = module_url
            return parsed
        prefix = body[:newline + 1]
        body = body[newline + 1:]
    scanner = _Scanner(body, module_url)
    scanner.run()
    return scanner.finish(prefix)


class _Scanner:
    def __init__(self, source, module_url):
        self.source = source
        self.module_url = module_url
        self.n = len(source)
        self.i = 0
        self.last = 0
        self.out = []
        self.stack = []
        self.mode_stack = []
        self.mode = "code"
        self.expr_ok = True
        self.stmt_start = True
        self.prev = ""
        self.after_dot = False
        self.awaiting_class_body = False
        self.class_depth = 0
        self.needs_wrap = False
        self.dependency_specifiers = []
        self._dep_seen = set()
        self.imports = []
        self.local_exports = []
        self.reexports = []
        self.star_exports = []
        self.hoisted_functions = []

    def finish(self, prefix):
        if self.last < self.n:
            self.out.append(self.source[self.last:])
        parsed = ParsedModule(
            prefix + "".join(self.out),
            self.needs_wrap,
            self.dependency_specifiers,
            self.imports,
            self.local_exports,
            self.reexports,
            self.star_exports,
            self.hoisted_functions,
        )
        parsed._module_url = self.module_url
        return parsed

    def run(self):
        source = self.source
        while self.i < self.n:
            if self.mode == "template":
                self._scan_template_char()
                continue
            char = source[self.i]
            if char in " \t\f\v":
                self.i += 1
                continue
            if char in "\r\n":
                self._newline()
                continue
            if char == "/" and self._starts_comment():
                self._scan_comment()
                continue
            if char == "/" and self.expr_ok and not self.after_dot:
                self.i = _scan_regex(source, self.i)
                self._finish_primary()
                continue
            if char in "'\"":
                self.i = _scan_string(source, self.i, char)
                self._finish_primary()
                continue
            if char == "`":
                self.mode_stack.append(self.mode)
                self.mode = "template"
                self.i += 1
                continue
            if _ident_start(char):
                self._word()
                continue
            if char == "{":
                self._open_brace()
                continue
            if char == "}":
                self._close_brace()
                continue
            if char == "(":
                self.stack.append("paren")
                self.expr_ok = True
                self.stmt_start = False
                self.prev = "("
                self.after_dot = False
                self.i += 1
                continue
            if char == ")":
                if self.stack:
                    self.stack.pop()
                self._finish_primary()
                self.prev = ")"
                self.i += 1
                continue
            if char == "[":
                self.stack.append("bracket")
                self.expr_ok = True
                self.stmt_start = False
                self.prev = "["
                self.after_dot = False
                self.i += 1
                continue
            if char == "]":
                if self.stack:
                    self.stack.pop()
                self._finish_primary()
                self.prev = "]"
                self.i += 1
                continue
            self._operator()

    def _word(self):
        start = self.i
        word, self.i = _read_ident(self.source, self.i)
        if self.after_dot:
            self.after_dot = False
            self._finish_primary()
            return
        if word == "import" and (self.expr_ok or self.stmt_start):
            if self._try_import(start):
                return
        if word == "export" and self.stmt_start and not self.stack:
            if self._try_export(start):
                return
        if self.stmt_start and not self.stack and not self.after_dot:
            name = _hoisted_function_name(self.source, start)
            if name is not None:
                self.hoisted_functions.append(name)
        if word == "class" and (self.expr_ok or self.stmt_start):
            self.awaiting_class_body = True
            self.class_depth = len(self.stack)
            self.expr_ok = False
            self.stmt_start = False
            self.prev = "class"
            return
        if word in _EXPR_KEYWORDS:
            self.expr_ok = True
            self.stmt_start = False
            self.prev = word
            return
        if word in _BLOCK_KEYWORDS:
            self.expr_ok = True
            self.stmt_start = True
            self.prev = word
            return
        if word in ("in", "instanceof", "of") and not self.expr_ok:
            self.expr_ok = True
            self.stmt_start = False
            self.prev = word
            return
        if word in _PRIMARY_KEYWORDS:
            self._finish_primary()
            self.prev = word
            return
        self._finish_primary()
        self.prev = word

    def _try_import(self, start):
        if self._is_meta_url(self.i):
            end = self.i + len(".meta.url")
            self._replace(start, end, json.dumps(self.module_url, ensure_ascii=False))
            self.needs_wrap = True
            self._finish_primary()
            return True
        peeked = _skip_gap(self.source, self.i)
        if peeked < self.n and self.source[peeked] == "(":
            return False
        if self.stack or not self.stmt_start:
            return False
        try:
            end, imports, specifier = _consume_import(self.source, self.i)
        except ValueError:
            return False
        self._add_dependency(specifier)
        self.imports.extend(imports)
        self._replace(start, end, "")
        self.needs_wrap = True
        self.expr_ok = True
        self.stmt_start = True
        self.prev = ";"
        return True

    def _try_export(self, start):
        try:
            kind, end, payload = _consume_export(self.source, self.i)
        except ValueError:
            return False
        self.needs_wrap = True
        if kind == "clause":
            names, specifier = payload
            if specifier is None:
                self.local_exports.extend(names)
            else:
                self._add_dependency(specifier)
                self.reexports.extend(
                    (specifier, local, exported) for local, exported in names
                )
            self._replace(start, end, "")
            self.expr_ok = True
            self.stmt_start = True
            self.prev = ";"
            return True
        if kind == "star":
            exported, specifier = payload
            self._add_dependency(specifier)
            if exported is None:
                self.star_exports.append(specifier)
            else:
                self.reexports.append((specifier, None, exported))
            self._replace(start, end, "")
            self.expr_ok = True
            self.stmt_start = True
            self.prev = ";"
            return True
        if kind == "declaration":
            keyword_at, names = payload
            self.local_exports.extend(names)
            self._replace(start, keyword_at, "")
            self.expr_ok = True
            self.stmt_start = True
            self.prev = ";"
            return True
        if kind == "default-declaration":
            keyword_at, local, prefix = payload
            self.local_exports.append((local, "default"))
            # The inserted name is not scanned again. A named declaration is.
            if prefix.startswith("function") or prefix.startswith("async function"):
                self.hoisted_functions.append(local)
            self._replace(start, keyword_at, prefix)
            self.expr_ok = True
            self.stmt_start = True
            self.prev = ";"
            return True
        if kind == "default-expression":
            self.local_exports.append(("__pyv8_default", "default"))
            self._replace(start, end, payload)
            self.expr_ok = False
            self.stmt_start = False
            self.prev = "ident"
            return True
        return False

    def _is_meta_url(self, index):
        tail = ".meta.url"
        end = index + len(tail)
        if self.source[index:end] != tail:
            return False
        if end < self.n and (_ident_char(self.source[end]) or self.source[end] == "."):
            return False
        return True

    def _add_dependency(self, specifier):
        if specifier not in self._dep_seen:
            self._dep_seen.add(specifier)
            self.dependency_specifiers.append(specifier)

    def _replace(self, start, end, text):
        if start > self.last:
            self.out.append(self.source[self.last:start])
        if text:
            self.out.append(text)
        self.last = end
        self.i = end

    def _finish_primary(self):
        self.expr_ok = False
        self.stmt_start = False
        self.after_dot = False

    def _newline(self):
        self.i += 1
        inside = self.stack and self.stack[-1] != "block"
        if inside or self.expr_ok:
            return
        self.expr_ok = True
        self.stmt_start = True
        self.prev = ";"

    def _starts_comment(self):
        nxt = self.i + 1
        return nxt < self.n and self.source[nxt] in "/*"

    def _scan_comment(self):
        source = self.source
        if source[self.i + 1] == "/":
            self.i += 2
            while self.i < self.n and source[self.i] not in "\r\n":
                self.i += 1
            return
        end = source.find("*/", self.i + 2)
        self.i = self.n if end < 0 else end + 2

    def _scan_template_char(self):
        source = self.source
        char = source[self.i]
        if char == "\\":
            self.i += 2 if self.i + 1 < self.n else 1
            return
        if char == "`":
            self.mode = self.mode_stack.pop() if self.mode_stack else "code"
            self.i += 1
            self._finish_primary()
            return
        if char == "$" and self.i + 1 < self.n and source[self.i + 1] == "{":
            self.mode_stack.append("template")
            self.mode = "code"
            self.stack.append("interp")
            self.expr_ok = True
            self.stmt_start = False
            self.prev = ""
            self.after_dot = False
            self.i += 2
            return
        self.i += 1

    def _open_brace(self):
        kind = "block"
        if self.awaiting_class_body and len(self.stack) == self.class_depth:
            self.awaiting_class_body = False
            kind = "block"
        elif self.prev in (")", "else", "do", "try", "finally", "=>"):
            kind = "block"
        elif self.stmt_start or not self.expr_ok:
            kind = "block"
        else:
            kind = "object"
        self.stack.append(kind)
        self.expr_ok = True
        self.stmt_start = kind == "block"
        self.prev = "{"
        self.after_dot = False
        self.i += 1

    def _close_brace(self):
        kind = self.stack.pop() if self.stack else "block"
        self.i += 1
        if kind == "interp":
            self.mode = self.mode_stack.pop() if self.mode_stack else "template"
            self._finish_primary()
            return
        if kind == "object":
            self._finish_primary()
            self.prev = "}"
            return
        self.expr_ok = True
        self.stmt_start = True
        self.prev = "}"
        self.after_dot = False

    def _operator(self):
        source = self.source
        char = source[self.i]
        nxt = source[self.i + 1] if self.i + 1 < self.n else ""
        if char == "." and nxt == "." and self.i + 2 < self.n and source[self.i + 2] == ".":
            self.expr_ok = True
            self.stmt_start = False
            self.prev = "..."
            self.after_dot = False
            self.i += 3
            return
        if char == "." and self.expr_ok and nxt.isdigit():
            self.i = _scan_number(source, self.i)
            self._finish_primary()
            return
        if char == ".":
            self.after_dot = True
            self.expr_ok = False
            self.stmt_start = False
            self.prev = "."
            self.i += 1
            return
        if char == "?" and nxt == "." and not (self.i + 2 < self.n and source[self.i + 2].isdigit()):
            self.after_dot = True
            self.expr_ok = False
            self.stmt_start = False
            self.prev = "?."
            self.i += 2
            return
        if char == "=" and nxt == ">":
            self.expr_ok = True
            self.stmt_start = False
            self.prev = "=>"
            self.after_dot = False
            self.i += 2
            return
        if char in "+-" and nxt == char and (self.expr_ok or self.stmt_start):
            self.expr_ok = True
            self.stmt_start = False
            self.prev = char + char
            self.after_dot = False
            self.i += 2
            return
        if char in "+-" and nxt == char:
            self._finish_primary()
            self.prev = char + char
            self.i += 2
            return
        if char.isdigit():
            self.i = _scan_number(source, self.i)
            self._finish_primary()
            return
        if char == ";":
            # A semicolon ends the statement. The next token can be `import`.
            self.expr_ok = True
            self.stmt_start = True
            self.prev = ";"
            self.after_dot = False
            self.i += 1
            return
        self.expr_ok = True
        self.stmt_start = False
        self.prev = char
        self.after_dot = False
        self.i += 1
        if self.i < self.n and source[self.i] == "=" and char in "=!<>+-*/%&|^":
            self.i += 1


def _read_ident(source, index):
    end = index + 1
    n = len(source)
    while end < n and _ident_char(source[end]):
        end += 1
    return source[index:end], end


def _scan_string(source, index, quote):
    index += 1
    n = len(source)
    while index < n:
        char = source[index]
        if char == "\\":
            index += 2 if index + 1 < n else 1
            continue
        if char == quote or char in "\r\n":
            return index + 1 if char == quote else index
        index += 1
    return index


def _scan_regex(source, index):
    index += 1
    n = len(source)
    in_class = False
    while index < n:
        char = source[index]
        if char == "\\":
            index += 2 if index + 1 < n else 1
            continue
        if char == "[" and not in_class:
            in_class = True
        elif char == "]" and in_class:
            in_class = False
        elif char == "/" and not in_class:
            index += 1
            while index < n and _ident_char(source[index]):
                index += 1
            return index
        elif char in "\r\n":
            return index
        index += 1
    return index


def _scan_number(source, index):
    n = len(source)
    if source[index] == "0" and index + 1 < n and source[index + 1] in "xXoObB":
        index += 2
        while index < n and (source[index].isalnum() or source[index] == "_"):
            index += 1
        return index
    if source[index] == ".":
        index += 1
    while index < n and (source[index].isdigit() or source[index] == "_"):
        index += 1
    if index < n and source[index] == "." and (index + 1 >= n or source[index + 1] != "."):
        index += 1
        while index < n and (source[index].isdigit() or source[index] == "_"):
            index += 1
    if index < n and source[index] in "eE":
        index += 1
        if index < n and source[index] in "+-":
            index += 1
        while index < n and (source[index].isdigit() or source[index] == "_"):
            index += 1
    if index < n and source[index] == "n":
        index += 1
    return index


def _skip_gap(source, index):
    n = len(source)
    while index < n:
        char = source[index]
        if char in " \t\r\n\f\v":
            index += 1
            continue
        if char == "/" and index + 1 < n and source[index + 1] == "/":
            index += 2
            while index < n and source[index] not in "\r\n":
                index += 1
            continue
        if char == "/" and index + 1 < n and source[index + 1] == "*":
            end = source.find("*/", index + 2)
            index = n if end < 0 else end + 2
            continue
        break
    return index


def _word_at(source, index, word):
    end = index + len(word)
    if source[index:end] != word:
        return False
    if end < len(source) and _ident_char(source[end]):
        return False
    if index > 0 and _ident_char(source[index - 1]):
        return False
    return True


def _decode_string(literal):
    quote = literal[0]
    body = literal[1:-1] if len(literal) >= 2 and literal[-1] == quote else literal[1:]
    out = []
    index = 0
    while index < len(body):
        char = body[index]
        if char != "\\" or index + 1 >= len(body):
            out.append(char)
            index += 1
            continue
        nxt = body[index + 1]
        mapped = {"n": "\n", "r": "\r", "t": "\t", "\\": "\\", "'": "'", '"': '"', "/": "/"}.get(nxt)
        if mapped is not None:
            out.append(mapped)
            index += 2
            continue
        if nxt == "u" and index + 6 <= len(body):
            hex_digits = body[index + 2:index + 6]
            try:
                out.append(chr(int(hex_digits, 16)))
                index += 6
                continue
            except ValueError:
                pass
        out.append(nxt)
        index += 2
    return "".join(out)


def _read_string_token(source, index):
    quote = source[index]
    end = _scan_string(source, index, quote)
    if end <= index or source[end - 1] != quote:
        raise ValueError("unterminated string")
    return _decode_string(source[index:end]), end


def _read_name(source, index):
    index = _skip_gap(source, index)
    if index >= len(source):
        raise ValueError("missing name")
    if source[index] in "'\"":
        return _read_string_token(source, index)
    if not _ident_start(source[index]):
        raise ValueError("missing name")
    return _read_ident(source, index)


def _consume_import(source, index):
    index = _skip_gap(source, index)
    if index >= len(source):
        raise ValueError("truncated import")
    bindings = []
    if source[index] in "'\"":
        specifier, index = _read_string_token(source, index)
        return _skip_module_suffix(source, index), bindings, specifier
    if source[index] == "*":
        local, index = _namespace_binding(source, index)
        specifier, index = _from_specifier(source, index)
        bindings.append(ImportBinding(local, None, specifier, True))
        return _skip_module_suffix(source, index), bindings, specifier
    if source[index] == "{":
        pairs, index = _import_clause(source, index)
        specifier, index = _from_specifier(source, index)
        bindings.extend(ImportBinding(local, exported, specifier) for exported, local in pairs)
        return _skip_module_suffix(source, index), bindings, specifier
    default, index = _read_name(source, index)
    if not _is_identifier(default):
        raise ValueError("default import is not an identifier")
    index = _skip_gap(source, index)
    extra = []
    namespace = None
    if index < len(source) and source[index] == ",":
        index = _skip_gap(source, index + 1)
        if index < len(source) and source[index] == "*":
            namespace, index = _namespace_binding(source, index)
        elif index < len(source) and source[index] == "{":
            extra, index = _import_clause(source, index)
        else:
            raise ValueError("import continuation")
    specifier, index = _from_specifier(source, index)
    bindings.append(ImportBinding(default, "default", specifier))
    if namespace is not None:
        bindings.append(ImportBinding(namespace, None, specifier, True))
    bindings.extend(ImportBinding(local, exported, specifier) for exported, local in extra)
    return _skip_module_suffix(source, index), bindings, specifier


def _namespace_binding(source, index):
    index = _skip_gap(source, index + 1)
    if not _word_at(source, index, "as"):
        raise ValueError("import * as")
    local, index = _read_name(source, index + 2)
    if not _is_identifier(local):
        raise ValueError("namespace name")
    return local, index


def _from_specifier(source, index):
    index = _skip_gap(source, index)
    if not _word_at(source, index, "from"):
        raise ValueError("from")
    index = _skip_gap(source, index + 4)
    if index >= len(source) or source[index] not in "'\"":
        raise ValueError("specifier")
    return _read_string_token(source, index)


def _import_clause(source, index):
    return _read_pairs(source, index, imported_first=True)


def _export_clause(source, index):
    return _read_pairs(source, index, imported_first=False)


def _read_pairs(source, index, imported_first):
    if source[index] != "{":
        raise ValueError("clause")
    index += 1
    pairs = []
    while True:
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "}":
            return pairs, index + 1
        left, index = _read_name(source, index)
        index = _skip_gap(source, index)
        right = left
        if _word_at(source, index, "as"):
            right, index = _read_name(source, index + 2)
            index = _skip_gap(source, index)
        if imported_first:
            exported, local = left, right
            if not _is_identifier(local):
                raise ValueError("import local")
            pairs.append((exported, local))
        else:
            local, exported = left, right
            if not _is_identifier(local) and local != "default":
                raise ValueError("export local")
            pairs.append((local, exported))
        if index < len(source) and source[index] == ",":
            index += 1
            continue
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "}":
            return pairs, index + 1
        raise ValueError("clause end")


def _skip_module_suffix(source, index):
    index = _skip_gap(source, index)
    if _word_at(source, index, "assert") or _word_at(source, index, "with"):
        index = _skip_gap(source, index + (6 if _word_at(source, index, "assert") else 4))
        if index < len(source) and source[index] == "{":
            index = _skip_balanced(source, index)
    index = _skip_gap(source, index)
    if index < len(source) and source[index] == ";":
        index += 1
    return index


def _skip_balanced(source, index):
    opening = source[index]
    closing = {"{": "}", "(": ")", "[": "]"}[opening]
    depth = 0
    n = len(source)
    while index < n:
        char = source[index]
        if char in "'\"`":
            if char == "`":
                index = _scan_template(source, index)
            else:
                index = _scan_string(source, index, char)
            continue
        if char == opening:
            depth += 1
        elif char == closing:
            depth -= 1
            if depth == 0:
                return index + 1
        index += 1
    return index


def _scan_template(source, index):
    index += 1
    n = len(source)
    while index < n:
        char = source[index]
        if char == "\\":
            index += 2 if index + 1 < n else 1
            continue
        if char == "`":
            return index + 1
        if char == "$" and index + 1 < n and source[index + 1] == "{":
            index = _skip_balanced(source, index + 1)
            continue
        index += 1
    return index


def _consume_export(source, index):
    index = _skip_gap(source, index)
    if index >= len(source):
        raise ValueError("truncated export")
    if source[index] == "{":
        pairs, index = _export_clause(source, index)
        specifier = None
        looked = _skip_gap(source, index)
        if _word_at(source, looked, "from"):
            specifier, index = _from_specifier(source, index)
        return "clause", _skip_module_suffix(source, index), (pairs, specifier)
    if source[index] == "*":
        return _consume_star_export(source, index)
    if _word_at(source, index, "default"):
        return _consume_default_export(source, index + 7)
    for keyword in ("async", "function", "class", "const", "let", "var"):
        if _word_at(source, index, keyword):
            return _consume_declaration_export(source, index)
    raise ValueError("export shape")


def _consume_star_export(source, index):
    looked = _skip_gap(source, index + 1)
    exported = None
    if _word_at(source, looked, "as"):
        exported, index = _read_name(source, looked + 2)
    else:
        index = looked
    specifier, index = _from_specifier(source, index)
    return "star", _skip_module_suffix(source, index), (exported, specifier)


def _consume_declaration_export(source, index):
    if _word_at(source, index, "async"):
        function_at = _skip_gap(source, index + 5)
        if not _word_at(source, function_at, "function"):
            raise ValueError("export async")
        name = _declaration_name(source, function_at)
        return "declaration", None, (index, [(name, name)])
    keyword = next(word for word in ("function", "class", "const", "let", "var") if _word_at(source, index, word))
    if keyword in ("function", "class"):
        name = _declaration_name(source, index)
        return "declaration", None, (index, [(name, name)])
    names = _binding_names(source, _skip_gap(source, index + len(keyword)))
    return "declaration", None, (index, [(name, name) for name in names])


def _hoisted_function_name(source, keyword_at):
    """Name of a top-level function declaration, or None.

    ``function*`` is included. A failed scan returns None so the parser keeps
    going; this does not decide whether the export itself is valid.
    """
    if _word_at(source, keyword_at, "async"):
        function_at = _skip_gap(source, keyword_at + 5)
        if function_at >= len(source) or not _word_at(source, function_at, "function"):
            return None
        keyword_at = function_at
    elif not _word_at(source, keyword_at, "function"):
        return None
    name_at = _skip_gap(source, keyword_at + 8)
    if name_at < len(source) and source[name_at] == "*":
        name_at = _skip_gap(source, name_at + 1)
    if name_at >= len(source) or not _ident_start(source[name_at]):
        return None
    name, _end = _read_ident(source, name_at)
    if not _is_identifier(name) or name in _RESERVED:
        return None
    return name


def _declaration_name(source, keyword_at):
    length = 8 if _word_at(source, keyword_at, "function") else 5
    name, _end = _read_name(source, keyword_at + length)
    if not _is_identifier(name):
        raise ValueError("declaration name")
    return name


def _consume_default_export(source, index):
    index = _skip_gap(source, index)
    async_function = False
    keyword_at = index
    if _word_at(source, index, "async"):
        function_at = _skip_gap(source, index + 5)
        if _word_at(source, function_at, "function"):
            async_function = True
            keyword_at = function_at
    if async_function or _word_at(source, keyword_at, "function") or _word_at(source, keyword_at, "class"):
        length = 8 if _word_at(source, keyword_at, "function") else 5
        name_at = _skip_gap(source, keyword_at + length)
        anonymous = name_at >= len(source) or not _ident_start(source[name_at])
        if anonymous:
            prefix = "async function __pyv8_default" if async_function else (
                "function __pyv8_default" if _word_at(source, keyword_at, "function")
                else "class __pyv8_default"
            )
            return "default-declaration", None, (name_at, "__pyv8_default", prefix)
        name, _end = _read_ident(source, name_at)
        prefix = ""
        resume = index if async_function else keyword_at
        return "default-declaration", None, (resume, name, prefix)
    end = _scan_expression(source, index)
    text = source[index:end].strip()
    if end < len(source) and source[end] == ";":
        end += 1
    return "default-expression", end, "const __pyv8_default=(" + text + ");"


def _binding_names(source, index):
    names = []
    while True:
        found, index = _binding_pattern(source, index)
        names.extend(found)
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "=":
            index = _scan_expression(source, index + 1)
            index = _skip_gap(source, index)
        if index < len(source) and source[index] == ",":
            index += 1
            continue
        return names


def _binding_pattern(source, index):
    index = _skip_gap(source, index)
    if index >= len(source):
        raise ValueError("binding")
    if source[index] == "{":
        return _pattern_object(source, index)
    if source[index] == "[":
        return _pattern_array(source, index)
    name, index = _read_name(source, index)
    if not _is_identifier(name):
        raise ValueError("binding name")
    return [name], index


def _pattern_object(source, index):
    index += 1
    names = []
    while True:
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "}":
            return names, index + 1
        if source.startswith("...", index):
            name, index = _read_name(source, index + 3)
            names.append(name)
        else:
            key, index = _read_name(source, index)
            index = _skip_gap(source, index)
            if index < len(source) and source[index] == ":":
                found, index = _binding_pattern(source, index + 1)
                names.extend(found)
            elif _is_identifier(key):
                names.append(key)
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "=":
            index = _scan_expression(source, index + 1)
            index = _skip_gap(source, index)
        if index < len(source) and source[index] == ",":
            index += 1
            continue
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "}":
            return names, index + 1
        raise ValueError("object pattern")


def _pattern_array(source, index):
    index += 1
    names = []
    while True:
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "]":
            return names, index + 1
        if index < len(source) and source[index] == ",":
            index += 1
            continue
        if source.startswith("...", index):
            found, index = _binding_pattern(source, index + 3)
            names.extend(found)
        else:
            found, index = _binding_pattern(source, index)
            names.extend(found)
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "=":
            index = _scan_expression(source, index + 1)
            index = _skip_gap(source, index)
        if index < len(source) and source[index] == ",":
            index += 1
            continue
        index = _skip_gap(source, index)
        if index < len(source) and source[index] == "]":
            return names, index + 1
        raise ValueError("array pattern")


def _scan_expression(source, index):
    """End of a default-export expression: semicolon, or a newline that closes it."""
    n = len(source)
    depth = 0
    expr_ok = True
    while index < n:
        char = source[index]
        if char in " \t\f\v":
            index += 1
            continue
        if char in "\r\n":
            if depth == 0 and not expr_ok:
                nxt = _skip_gap(source, index)
                if nxt >= n or not _continues_expression(source, nxt):
                    return index
            index += 1
            continue
        if char == ";" and depth == 0:
            return index
        if char == "/" and index + 1 < n and source[index + 1] in "/*":
            if source[index + 1] == "/":
                index += 2
                while index < n and source[index] not in "\r\n":
                    index += 1
            else:
                end = source.find("*/", index + 2)
                index = n if end < 0 else end + 2
            continue
        if char == "/" and expr_ok:
            index = _scan_regex(source, index)
            expr_ok = False
            continue
        if char in "'\"":
            index = _scan_string(source, index, char)
            expr_ok = False
            continue
        if char == "`":
            index = _scan_template(source, index)
            expr_ok = False
            continue
        if char in "([{":
            depth += 1
            expr_ok = True
            index += 1
            continue
        if char in ")]}":
            if depth == 0:
                return index
            depth -= 1
            expr_ok = False
            index += 1
            continue
        if _ident_start(char):
            word, index = _read_ident(source, index)
            expr_ok = word in ("in", "instanceof", "of") and not expr_ok
            if word in ("in", "instanceof", "of"):
                expr_ok = True
            else:
                expr_ok = False
            continue
        if char.isdigit():
            index = _scan_number(source, index)
            expr_ok = False
            continue
        expr_ok = True
        index += 1
    return index


def _continues_expression(source, index):
    char = source[index]
    if char in ".(['\"`+-*/%&|^<>=?,?:":
        return True
    if _ident_start(char):
        word, _end = _read_ident(source, index)
        return word in ("in", "instanceof", "of")
    return False
