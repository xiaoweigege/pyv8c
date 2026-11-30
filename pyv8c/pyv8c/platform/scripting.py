"""Script execution, inline handlers and JS helpers for a Page."""

import json
from collections import deque
from urllib.parse import urljoin

from pyv8c import pyv8

from ..foundation.host_errors import HostStateError
from ..foundation.tasks import TaskSource
from ..foundation.error_policy import control_exceptions
from .module_source import parse_module


class ScriptController:
    """Own script-queue state and execution; runs on the owning Page thread."""

    #: Compiled ad-hoc scripts kept so a repeated evaluate skips compilation.
    COMPILE_CACHE_LIMIT = 32
    # Lexical completion is empty, so the expression hands the object back.
    _REGISTRY_INIT = "const __pyv8_module_ns = Object.create(null);\n__pyv8_module_ns"
    _REGISTRY_CLEAR = (
        "for (var __pyv8_k of Object.getOwnPropertyNames(__pyv8_module_ns))"
        " delete __pyv8_module_ns[__pyv8_k];"
    )

    def __init__(self, page):
        self.page = page
        self.dom_blocking_scripts = 0
        self.queue = deque()
        self.defer = deque()
        self.module_cache = {}
        # (source, filename) -> pyv8.Script, most recently used last.
        self._compiled = {}
        # The realm this controller settles promises in; pinned so that a call in flight
        # keeps belonging to the document that made it, and dropped with that document.
        self._realm_owner = None
        # One lexical registry per V8 context. A new context declares it again.
        self._module_registry_ready = False
        self._module_registry_context = None
        # Modules currently evaluating. Dynamic import re-enters before the cache bit.
        self._module_trail = set()
        # One runner per module script on the stack. The script calls the top one
        # after its function exports exist and before the rest of the body.
        self._dep_runners = []

    def reset(self):
        self.dom_blocking_scripts = 0
        self.queue.clear()
        self.defer.clear()
        self.module_cache.clear()
        self._module_trail.clear()
        self._dep_runners.clear()
        # Compiled scripts die with the context they were created in.
        self._compiled.clear()
        context = getattr(self.page, "v8_context", None)
        same = (
            self._module_registry_ready
            and context is not None
            and context is self._module_registry_context
        )
        if context is None or context is not self._module_registry_context:
            self._module_registry_ready = False
            self._module_registry_context = None
        if not same:
            return
        try:
            context.exec_js(self._REGISTRY_CLEAR)
        except control_exceptions():
            raise
        except BaseException:
            self._module_registry_ready = False
            self._module_registry_context = None

    def clear_js_helpers(self):
        self._realm_owner = None

    @property
    def _realm(self):
        """The realm this controller borrows its promises from.

        The realm owns the context, so it is also what answers once that context is gone: a
        promise or a microtask built by the replaced document reaches the realm it was made
        in, not whichever realm the page has by then.
        """
        realm = self._realm_owner
        if realm is None:
            realm = self._realm_owner = self.page.realm
        return realm

    def make_promise(self):
        return self._realm.make_promise()

    def promise_resolve(self, value):
        return self._realm.promise_resolve(value)

    def retain_object(self, value):
        return self._realm.retain_object(value)

    def enqueue_microtask(self, callback):
        """Queue *callback* as a microtask, in FIFO with promise reactions."""
        return self._realm.enqueue_microtask(callback)

    def evaluate(self, script, filename=None):
        return self.run(self._evaluate_script, script, filename)

    def _evaluate_script(self, script, filename):
        return self.page.v8_context.exec_js(self._compiled_script(script, filename))

    def run(self, operation, *args):
        try:
            if self.page.closed or self.page.profile.closed:
                raise HostStateError("Page is closed")
            target = self.page._devtools_target
            if target is not None:
                target.before_script()
            try:
                return operation(*args)
            finally:
                if target is not None:
                    target.after_script()
        finally:
            self.page.executor.after_callback()

    def _compiled_script(self, script, filename):
        key = (str(script), filename)
        compiled = self._compiled.get(key)
        if compiled is not None:
            self._compiled[key] = compiled
            return compiled
        compiled = pyv8.Script(self.page.v8_context, str(script), filename)
        self._compiled[key] = compiled
        if len(self._compiled) > self.COMPILE_CACHE_LIMIT:
            self._compiled.pop(next(iter(self._compiled)))
        return compiled

    def execute_script(self, node, source, filename=None):
        """Run one classic script with ``document.currentScript`` set to *node*.

        The IDL attribute is non-null only while the script is on the stack.
        """
        if self._sandboxed("allow-scripts"):
            return False
        if not getattr(node, 'attributes', {}).get('src'):
            nonce = str(getattr(node, 'attributes', {}).get('nonce', ''))
            if not self.page.navigation.content_policy.allows_inline(nonce, source_text=source):
                return False
        if getattr(node, "_script_executed", False):
            return True
        node._script_executed = True
        document = self.page.document
        previous = document.current_script
        document.current_script = node
        try:
            if str(getattr(node, "get_type", lambda: "")() or "").lower() == "module":
                self.execute_module(source, filename or self.page.url)
            else:
                self.evaluate(source, filename=filename or self.page.url)
            return True
        except control_exceptions():
            raise
        except BaseException as exc:
            document.current_script = previous
            # The exception carries the position, so the page gets the throw site.
            self.page.lifecycle.dispatch_script_error(
                node, exc,
                filename=str(getattr(exc, "filename", "") or ""),
                line=int(getattr(exc, "line", 0) or 0),
                column=int(getattr(exc, "column", 0) or 0),
            )
            return False
        finally:
            document.current_script = previous
            self.page.executor.after_callback()

    def execute_module(self, source, filename):
        """Execute one module as a classic script.

        Dependencies are fetched before the body, then executed from the body
        once exported function bindings are installed. ``const`` / ``let`` /
        ``class`` exports stay at the end of the body. A module already on the
        trail is skipped, so a cycle observes function exports only.
        """
        key = str(filename)
        if key in self.module_cache or key in self._module_trail:
            return
        self._prepare_namespace(key)
        self._module_trail.add(key)
        try:
            parsed = parse_module(source, key)
            loaded = []
            urls = {}
            for specifier in parsed.dependency_specifiers:
                dep_url = urljoin(key, specifier)
                dep = self.page.resource_fetcher.load_resource(
                    dep_url, self._module_request(),
                )
                actual = str(dep.url or dep_url)
                urls[specifier] = actual
                loaded.append((dep.body_text(), actual))
            # A dependency called from the parent script must not checkpoint.
            # The outermost evaluate still drains microtasks before the cache bit.
            nested = bool(self._dep_runners)

            def run_deps():
                for body, actual in loaded:
                    self.execute_module(body, actual)

            self._dep_runners.append(run_deps)
            try:
                script = parsed.render(urls)
                if nested:
                    self._evaluate_script(script, key)
                else:
                    self.evaluate(script, filename=key)
                self.module_cache[key] = True
            finally:
                self._dep_runners.pop()
        finally:
            self._module_trail.discard(key)

    def _run_module_deps(self):
        if not self._dep_runners:
            return
        self._dep_runners[-1]()

    def import_module_namespace(self, specifier, referrer):
        """Load *specifier* and return its namespace object for dynamic ``import()``."""
        if not isinstance(referrer, str) or not referrer:
            referrer = self.page.url or ""
        requested = urljoin(referrer, str(specifier))
        if requested in self.module_cache or requested in self._module_trail:
            return self._namespace_object(requested)
        dep = self.page.resource_fetcher.load_resource(requested, self._module_request())
        actual = str(dep.url or requested)
        if actual in self.module_cache or actual in self._module_trail:
            return self._namespace_object(actual)
        self.execute_module(dep.body_text(), actual)
        return self._namespace_object(actual)

    @staticmethod
    def _module_request():
        return {
            "method": "GET",
            "mode": "cors",
            "destination": "script",
            "resource_type": "script",
        }

    def _ensure_registry(self):
        context = self.page.v8_context
        if context is None or context is not self._module_registry_context:
            self._module_registry_ready = False
            self._module_registry_context = None
        if self._module_registry_ready:
            return
        if context is None:
            raise HostStateError("Page is closed")
        context.exec_js(self._REGISTRY_INIT)
        context.expose(__pyv8_run_module_deps=self._run_module_deps)
        self._module_registry_ready = True
        self._module_registry_context = context

    def _prepare_namespace(self, key):
        self._ensure_registry()
        self.page.v8_context.exec_js(
            "__pyv8_module_ns[" + json.dumps(key) + "]=Object.create(null)"
        )

    def _namespace_object(self, key):
        self._ensure_registry()
        return self.page.v8_context.exec_js(
            "__pyv8_module_ns[" + json.dumps(key) + "]"
        )

    def _sandboxed(self, token):
        """True when this realm is sandboxed without granting *token*."""
        tokens = self.page.services.sandbox_tokens
        return tokens is not None and token not in tokens

    def node_adopted(self, node):
        if getattr(node, "localName", "") == "script":
            self.dynamic_script_updated(node)

    def dynamic_script_updated(self, node):
        page = self.page
        if page.closed or getattr(node, "_script_executed", False) or (getattr(node, "_resource_started", False) and getattr(node, "_dynamic_started", False)):
            return
        if self._sandboxed("allow-scripts"):
            return
        # A detached script does not fetch or execute; adoption retries once connected.
        parent = getattr(node, "parentNode", None)
        connected = False
        while parent is not None:
            if parent is page.document:
                connected = True
                break
            parent = getattr(parent, "parentNode", None)
        if not connected:
            return
        node._dynamic_started = True
        node._parser_script = False
        node._script_defer = False
        node._resource_started = False
        if node.get_src():
            # Dynamically inserted classic scripts are async by default; async=false
            # keeps insertion order.
            node._resource_async = bool(node.get_async())
            if not node._resource_async:
                self.dom_blocking_scripts += 1
                self.queue.append(node)
            #: A classic script is a no-cors load; a module script, and one that says
            #: ``crossorigin``, asks for CORS.
            script_request = {"method": "GET", "resource_type": "script"}
            if str(node.attributes.get("type", "")).lower() == "module" \
                    or node.attributes.get("crossorigin") is not None:
                script_request["mode"] = "cors"
            page.document_resources.track_document_resource(node, node.get_src(), script_request, "script")
        else:
            # A script's source is its text content: _raw_text only holds the parse-time
            # copy, which a script built with textContent has none of.
            source = node.get_textContent() or getattr(node, "_raw_text", "")
            if source:
                module = str(node.get_type() or "").lower() == "module"
                if module:
                    page.tasks.post(
                        lambda n=node, text=source: self.execute_script(n, text, page.url))
                else:
                    self.execute_script(node, source, page.url)

    def install_inline_handler(self, node, name, source):
        if self._sandboxed("allow-scripts"):
            return
        try:
            name = str(name).lower()
            target = node._handler_target(name)
            if target is None:
                return
            parameters = 'event,source,lineno,colno,error' \
                if name == 'onerror' and target is self.page.window else 'event'
            fn = self.page.v8_context.exec_js('(function(' + parameters + '){' + str(source) + '\n})')
            node._set_handler(name, fn)
        except control_exceptions():
            raise
        except BaseException as exc:
            self.page.lifecycle.dispatch_script_error(node, exc)

    def drain_script_queue(self):
        page = self.page
        while self.queue and getattr(self.queue[0], "_resource_done", False):
            node = self.queue.popleft()
            response, error = node._resource_response, node._resource_error
            if error:
                page.lifecycle.dispatch_script_error(node, error)
            elif response is None:
                self.execute_script(node, getattr(node, "_inline_source", ""), page.url)
            else:
                self.execute_script(node, response.body_text(), response.url or page.url)
                page.lifecycle.dispatch_page_event("load", node, {"bubbles": False})
            if error or response is not None:
                page.lifecycle.dispatch_progress_event(node, "loadend")
            self.dom_blocking_scripts = max(0, self.dom_blocking_scripts - 1)
        if not self.dom_blocking_scripts and page.navigation.parser is not None and not page.navigation.parser.done:
            page.tasks.post(
                lambda generation=page.navigation.generation: page.navigation.resume_parser(generation),
                TaskSource.PARSER,
            )
        if page.navigation.parser_done:
            self.run_deferred_scripts()

    def run_deferred_scripts(self):
        page = self.page
        if page.closed or not page.navigation.parser_done:
            return
        identity = (page.navigation.generation, page.document)
        while self.defer:
            if not page.lifecycle._current_document(identity):
                return
            node = self.defer[0]
            if not getattr(node, "_resource_done", False):
                return
            self.defer.popleft()
            response, error = node._resource_response, node._resource_error
            if error:
                page.lifecycle.dispatch_script_error(node, error)
            else:
                source = getattr(node, "_inline_source", "")
                if response is not None:
                    source = response.body_text()
                self.execute_script(node, source, (response.url if response is not None else page.url) or page.url)
                if not page.lifecycle._current_document(identity):
                    return
                if response is not None:
                    page.lifecycle.dispatch_page_event("load", node, {"bubbles": False})
                    page.lifecycle.dispatch_progress_event(node, "loadend")
        page.lifecycle.maybe_fire_dom_content_loaded()
