"""Rate limited snapshots for Chromium's legacy performance.memory API."""
import time

_REFRESH_INTERVAL = 0.05


class HeapMemoryCache:
    """One execution thread shares its snapshot across document realms."""

    def __init__(self):
        self._updated = None
        self._values = {}

    def snapshot(self, read):
        now = time.monotonic()
        if self._updated is None or now - self._updated >= _REFRESH_INTERVAL:
            raw = read()
            external = raw.get('external', 0)
            self._values = {
                'used': raw.get('used', 0) + external,
                'total': raw.get('physical', raw.get('total', 0)) + external,
                'limit': raw.get('limit', 0),
            }
            self._updated = now
        return dict(self._values)
