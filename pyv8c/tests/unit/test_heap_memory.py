"""HeapMemoryCache matches Chromium's legacy performance.memory semantics."""
from pyv8c.foundation import heap_memory
from pyv8c.foundation.heap_memory import HeapMemoryCache


def test_snapshot_returns_raw_bytes_with_external_memory_added(monkeypatch):
    now = [10.0]
    monkeypatch.setattr(heap_memory.time, 'monotonic', lambda: now[0])
    cache = HeapMemoryCache()
    values = {'used': 1_148_203, 'total': 13_192_407, 'physical': 13_192_408,
              'external': 500, 'limit': 4_395_630_592}
    assert cache.snapshot(lambda: values) == {
        'used': 1_148_703, 'total': 13_192_908, 'limit': 4_395_630_592}
    result = cache.snapshot(lambda: values)
    result['used'] = 0
    assert cache.snapshot(lambda: values)['used'] == 1_148_703


def test_snapshot_refreshes_after_fifty_milliseconds(monkeypatch):
    now = [10.0]
    monkeypatch.setattr(heap_memory.time, 'monotonic', lambda: now[0])
    cache = HeapMemoryCache()
    reads = []
    def read():
        reads.append(round(now[0] - 10.0, 3))
        return {'used': 100 + len(reads), 'total': 1000, 'limit': 4_395_630_592}
    assert cache.snapshot(read)['used'] == 101
    now[0] += 0.049
    assert cache.snapshot(read)['used'] == 101
    assert reads == [0.0]
    now[0] = 10.05
    assert cache.snapshot(read)['used'] == 102
    assert reads == [0.0, 0.05]
