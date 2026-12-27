"""Document resource ownership, readiness and element completion."""
import time
from urllib.parse import urlsplit

from pyv8c import pyv8
from ...foundation.environment import environment_of
from ...foundation.logging import logger
from ...foundation.load_handle import LoadHandle
from ...foundation.system_fonts import table_of
from ...foundation.urls import absolute_url
from ...web.dom.fonts import css_font_fetches
from .tracker import DocumentResource, DocumentResourceTracker
from .discovery import NodeSnapshot, discover
from .completion import ResourceCompletion
from .timing import record_resource_timing


class _CssFontLoad:
    """Timing carrier for one CSS ``@font-face`` fetch.

    The stylesheet link already fired its own load. This object only exists so the
    font has a resource-timing initiator of ``css`` and a place to swallow the
    loadstart the tracker posts onto every document resource.
    """

    _resource_initiator = "css"

    def _dispatch_event(self, event=None, *_extra):
        return True


class DocumentResourceController:
    def __init__(self, page, controller, frames):
        self.page, self.controller, self.frames = page, controller, frames
        self.tracker = DocumentResourceTracker()
        self.completion = ResourceCompletion(page)
        #: Document-scoped preloads: a link's bytes answer the element that asks next.
        self._preloads = {}

    @property
    def has_pending(self):
        return self.tracker.has_pending

    def reset(self):
        """Cancel what the previous document still had in flight, and drop it.

        A cancelled load never completes, so its entry, left behind, would keep counting
        as outstanding -- which is how one image still loading when a navigation committed
        held the next document's ``load`` for the whole navigation budget.
        """
        self._preloads.clear()
        items = self.tracker.clear()
        first_error = None
        for item in items:
            try:
                self._cancel(item)
            except BaseException as exc:
                if first_error is None:
                    first_error = exc
        if first_error is not None:
            raise first_error

    def _cancel(self, item):
        item.handle.cancel()

    def outstanding(self):
        return self.tracker.outstanding()

    def cancel_node(self, node):
        for entry in self._preloads.values():
            entry["waiters"] = [waiter for waiter in entry.get("waiters", ())
                                if waiter[0] is not node]
        for token, item in self.tracker.for_node(node):
            self.tracker.take(token)
            self._cancel(item)

    def restart_element_resource(self, node, *, force=False):
        """A load-bearing write replaced the URL: drop the load in flight, then discover."""
        self.cancel_node(node)
        node._resource_started = False
        if not force and getattr(node, "localName", "") in ("audio", "video"):
            # Chromium's media load algorithm runs in its own task, so a preload hint
            # written right after src is already in place when resource selection runs.
            page = self.page
            if not page.closed:
                page.tasks.post(lambda: self.discover_element_resource(node))
            return
        self.discover_element_resource(node, force=force)

    def discover_element_resource(self, node, *, force=False):
        page = self.page
        if page.closed or getattr(node, "_resource_started", False):
            return
        spec = discover(NodeSnapshot.capture(node, page.services.sandbox_tokens), force=force)
        if spec is None:
            return
        node._resource_started = True
        rel = str(node.attributes.get("rel", "")).lower().split() if getattr(node, "localName", "") == "link" else []
        preload = "preload" in rel
        if not preload:
            key = (spec.url, spec.kind)
            entry = self._preloads.get(key)
            if entry is not None:
                if entry["done"]:
                    page.tasks.post(lambda: self._complete_preloaded(node, spec.kind, entry))
                else:
                    entry["waiters"].append((node, spec.kind))
                return
        if spec.kind == "script":
            node._resource_async = spec.async_script
            if not spec.async_script and not getattr(node, "_script_defer", False) and not getattr(node, "_parser_script", False):
                page.scripts.dom_blocking_scripts += 1
                page.scripts.queue.append(node)
        if preload:
            self._preloads[(spec.url, spec.kind)] = {
                "node": node, "kind": spec.kind, "done": False,
                "response": None, "error": None, "waiters": [],
            }
        self.track_document_resource(node, spec.url, dict(spec.options), spec.kind)

    def track_document_resource(self, node, url, request, kind):
        page = self.page
        # Where the entry's timing starts: the request is issued from here.
        node._resource_request_start = page.services.realm_services.performance.clock.now_ms()
        #: The same instant on the shared clock, so the child document's own timeline can
        #: start where its request did.
        node._resource_monotonic_start = time.perf_counter()
        generation = page.navigation.generation
        handle = LoadHandle()
        item = DocumentResource(generation, node, kind, handle)
        token = self.tracker.add(item)

        def terminal(completed):
            if completed.cancelled:
                page.tasks.post(lambda: self._release_cancelled(token, item))
        handle.add_done_callback(terminal)

        def done(response, error):
            if error is not None and not handle.cancelled:
                # The page only ever hears Chrome's wording, so the reason lands here.
                logger.debug("resource failed: {} ({})", url, error)
            if not handle.cancelled:
                page.tasks.post(lambda: self.complete_document_resource(token, generation, response, error, handle))

        # Document ownership survives transport completion until element completion.
        page.resource_ownership.track(handle)
        try:
            handle.bind_transport(self.controller.load_resource_async(url, request, done))
        except BaseException:
            self.tracker.take(token)
            self._cancel(item)
            raise
        # Chromium starts the load in its own task, and fires this once.
        page.tasks.post(lambda: page.lifecycle.dispatch_progress_event(node, "loadstart"))
        return handle

    def begin_frame_document(self, node, child):
        """A carried document has a load barrier even without a transport."""
        page = self.page
        handle = LoadHandle()
        item = DocumentResource(page.navigation.generation, node, 'iframe', handle,
                                child_services=child.services)
        token = self.tracker.add(item)
        page.resource_ownership.track(handle)
        def terminal(completed):
            if completed.cancelled:
                page.tasks.post(lambda: self._release_cancelled(token, item))
        handle.add_done_callback(terminal)
        return token, item

    def _release_cancelled(self, token, item):
        if self.tracker.get(token) is not item:
            return
        self.tracker.take(token)
        if not self.page.closed and item.generation == self.page.navigation.generation:
            self.page.lifecycle.maybe_fire_document_load()

    @staticmethod
    def _response_length(response):
        try:
            return len(getattr(response, "body", None) or b"")
        except TypeError:
            return 0

    @staticmethod
    def _render_blocking(node):
        """Whether Chrome marks this resource render-blocking: a parser-inserted
        stylesheet or classic script in the head (async/defer/module are not)."""
        if not getattr(node, "_parser_created", False) and not getattr(node, "_parser_script", False):
            return False
        parent = getattr(node, "parentNode", None)
        if str(getattr(parent, "localName", "") or "").lower() != "head":
            return False
        name = str(getattr(node, "localName", "") or "").lower()
        attrs = getattr(node, "attributes", {})
        if name == "script":
            if str(attrs.get("type", "")).lower() == "module":
                return False
            return not ("async" in attrs or "defer" in attrs
                        or getattr(node, "_resource_async", False)
                        or getattr(node, "_script_defer", False))
        if name == "link":
            return "stylesheet" in str(attrs.get("rel", "")).lower().split()
        return False

    def record_resource_timing(self, node, kind, response):
        """Hand the realm one ``resource`` record: the URL, the initiator and the span."""
        clock = self.page.services.realm_services.performance.clock
        start = getattr(node, "_resource_request_start", None) or clock.now_ms()
        record_resource_timing(
            self.page.services.realm_services.performance,
            initiator=getattr(node, "_resource_initiator", None)
                      or str(getattr(node, "localName", "") or kind),
            url=str(getattr(response, "url", "") or ""),
            start=start,
            end=clock.now_ms(),
            response=response,
            render_blocking=self._render_blocking(node),
        )

    @staticmethod
    def _response_content_type(response):
        headers = getattr(response, "headers", None)
        getter = getattr(headers, "fn_get", None) if headers is not None else None
        if getter is None:
            return ""
        value = getter("content-type")
        return "" if value is None or value is pyv8.Null else str(value)

    def _complete_preloaded(self, node, kind, entry):
        """An element that asked for a URL already preloaded gets the same bytes."""
        if not getattr(node, "isConnected", True):
            return
        response, error = entry["response"], entry["error"]
        self.completion.complete(node, kind, response, error, self._response_length)
        self.page.lifecycle.maybe_fire_document_load()

    def complete_document_resource(self, token, generation, response, error, handle=None):
        page = self.page
        item = self.tracker.valid(token, generation)
        if item is None or generation != page.navigation.generation or page.closed or (handle is not None and handle.cancelled):
            return
        node, kind, _handle = item.node, item.kind, item.handle
        if error is None and response is not None:
            self.record_resource_timing(node, kind, response)
        preload = next((entry for entry in self._preloads.values()
                        if entry.get("node") is node and not entry["done"]), None)
        if preload is not None:
            preload["done"] = True
            preload["response"] = response
            preload["error"] = error
            for waiter, waiter_kind in preload.get("waiters", ()):
                if waiter.isConnected:
                    self.completion.complete(waiter, waiter_kind, response, error,
                                             self._response_length)
            preload["waiters"] = []
        if kind == "iframe" and not error:
            response._navigation_started = getattr(node, "_resource_monotonic_start", None)
            # ``when_loaded`` resolves on the child realm's owner thread, and
            # touching page state must happen on this Page's owner thread.
            def child_loaded(ok):
                page.tasks.post(lambda: self.finish_iframe_resource(token, generation, node, ok))
            child = self.frames.load_iframe_response(node, response, child_loaded)
            item.child_services = child.services
            item.child_generation = child.navigation.generation
            return
        self.tracker.take(token)
        _handle.finish()
        self.completion.complete(node, kind, response, error, self._response_length)

    def finish_iframe_resource(self, token, generation, node, ok):
        page = self.page
        if generation != page.navigation.generation or page.closed:
            return
        services = getattr(node, "_child_services", None)
        child = getattr(getattr(services, "_page_realm", None), "page", None)
        item = self.tracker.frame_matches(token, generation, node, services, child)
        if item is None:
            return
        self.tracker.take(token)
        item.handle.finish()
        self.frames.dispatch_frame_completion(node, ok)

    def load_css_fonts(self):
        """Fetch the remote file for each used face in an external stylesheet.

        Called when a sheet's bytes arrive and again when the parser finishes, so
        either order (sheet first, or the rule that uses the family first) still
        issues the request. The same absolute URL is requested once per document.
        """
        page = self.page
        document = getattr(page, "document", None)
        if page.closed or document is None:
            return
        seen = document.__dict__.get("_css_font_urls")
        if seen is None:
            seen = set()
            document._css_font_urls = seen
        table = table_of(environment_of(page.services))
        for node, raw in css_font_fetches(document, table):
            base = str(getattr(node, "_stylesheet_response_url", "") or "")
            if not base:
                continue
            target = absolute_url(raw, base)
            if urlsplit(target).scheme.lower() not in ("http", "https"):
                continue
            if target in seen:
                continue
            seen.add(target)
            self._fetch_css_font(target, base)

    def _fetch_css_font(self, target, sheet_url):
        # referrer_url is the stylesheet. initiator_url would also move the session
        # origin, and a CSS font's Origin has to stay the document's.
        self.track_document_resource(_CssFontLoad(), target, {
            "method": "GET",
            "destination": "font",
            "resource_type": "font",
            "mode": "cors",
            "referrer_url": sheet_url,
        }, "font")
