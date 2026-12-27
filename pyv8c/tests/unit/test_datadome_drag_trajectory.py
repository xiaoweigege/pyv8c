"""The captcha drag trajectory tracks Chrome's pointer-move signal ranges."""
import importlib.util
import math
import random
import statistics
from pathlib import Path

import pytest

pytest.importorskip('pyv8c.pyv8')


@pytest.fixture(scope='module')
def example():
    path = Path(__file__).resolve().parents[3] / 'examples/datadome/neimanmarcus.py'
    spec = importlib.util.spec_from_file_location('datadome_drag_test', path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _signals(points):
    """Geometry-only equivalents of the DataDome move-analyzer signals."""
    coords = [(math.floor(x), math.floor(y)) for x, y in points]
    xs = [point[0] for point in coords]
    ys = [point[1] for point in coords]
    pairs = list(zip(coords, coords[1:]))

    up = sum(abs(b[1] - a[1]) for a, b in pairs if b[1] < a[1])
    down = sum(abs(b[1] - a[1]) for a, b in pairs if b[1] >= a[1])
    path = sum(math.hypot(b[0] - a[0], b[1] - a[1]) for a, b in pairs)
    straight = math.hypot(coords[-1][0] - coords[0][0],
                          coords[-1][1] - coords[0][1]) / path if path else 1.0

    mean_y = statistics.mean(ys)
    ysd = math.sqrt(sum((y - mean_y) ** 2 for y in ys) / len(ys))

    first, last = coords[0], coords[-1]
    span = math.hypot(last[0] - first[0], last[1] - first[1])
    slope = (last[1] - first[1]) / (last[0] - first[0])
    deviations = []
    for x, y in coords:
        distance = abs((last[0] - first[0]) * (first[1] - y)
                       - (first[0] - x) * (last[1] - first[1])) / span
        side = y - (slope * x + first[1] - slope * first[0])
        deviations.append((side, distance))
    max_below = max((distance for side, distance in deviations if side >= 0), default=0.0)
    max_above = max((distance for side, distance in deviations if side <= 0), default=0.0)

    width = max(xs) - min(xs)
    buckets = [[] for _ in range(30)]
    for x, y in coords:
        if width:
            index = min(29, int((x - min(xs)) / width * 30))
        else:
            index = 0
        buckets[index].append(y)
    means = [(min(xs) + i * width / 30, statistics.mean(bucket))
             for i, bucket in enumerate(buckets) if bucket]
    lower = upper = 0.0
    if len(means) >= 2:
        start, end = means[0], means[-1]
        bucket_slope = (end[1] - start[1]) / (end[0] - start[0])
        intercept = start[1] - bucket_slope * start[0]
        for (x0, y0), (x1, y1) in zip(means, means[1:]):
            area = (x1 - x0) * (abs(bucket_slope * x0 + intercept - y0)
                                + abs(bucket_slope * x1 + intercept - y1)) / 2
            if (y0 + y1) / 2 < bucket_slope * (x0 + x1) / 2 + intercept:
                upper += area
            else:
                lower += area
    return {
        'xs': xs, 'ys': ys, 'straight': straight, 'up': up, 'down': down,
        'ysd': ysd, 'max_below': max_below, 'max_above': max_above,
        'lower': lower, 'upper': upper,
    }


@pytest.mark.parametrize('seed', [1, 2, 3, 7, 11, 19, 23, 31])
def test_drag_points_match_fast_direct_manual_movement(example, seed):
    start_x, start_y = 100.0, 600.0
    end_x = start_x + 320.0 + (seed * 5 % 6) * 70.0
    end_y = start_y + (seed * 7 % 17) - 8.0
    points = example._drag_points(start_x, start_y, end_x, end_y, random.Random(seed))
    signals = _signals(points)
    xs = signals['xs']

    assert 11 <= len(points) <= 39
    assert abs(points[-1][0] - end_x) <= 1.0
    assert abs(points[-1][1] - end_y) <= 0.6
    assert min(xs) >= start_x - 0.5
    assert max(xs) <= end_x + 0.5
    assert all(b >= a for a, b in zip(xs, xs[1:]))

    assert 0.99 <= signals['straight'] <= 1.0
    assert signals['up'] <= 24.0
    assert signals['down'] <= 24.0
    assert signals['ysd'] <= 9.0
    assert signals['max_below'] <= 8.5
    assert signals['max_above'] <= 8.5
    assert signals['lower'] + signals['upper'] <= 4000.0


@pytest.mark.parametrize('seed', [1, 2, 3, 7, 11, 19, 23, 31])
def test_approach_points_stay_short_and_land_on_the_handle(example, seed):
    points = example._approach_points(400.0, 300.0, 220.0,
                                      random.Random(seed), 1280.0, 720.0)

    assert 60 <= len(points) <= 84
    assert len(points) >= 50
    assert abs(points[-1][0] - 400.0) <= 2.0
    assert abs(points[-1][1] - 300.0) <= 2.0
    assert all(0.0 <= x <= 1280.0 and 0.0 <= y <= 720.0 for x, y in points)


class _RecordingMouse:
    def __init__(self):
        self.moves = []

    async def move(self, x, y, **kwargs):
        self.moves.append((x, y, kwargs))


async def test_scheduled_move_distributes_coalesced_samples(example):
    mouse = _RecordingMouse()
    points = [(100.0 + index * 10.0, 600.0 + index * 0.5) for index in range(60)]
    rnd = random.Random(7)
    original_sleep = example.asyncio.sleep

    async def no_sleep(_delay):
        pass

    example.asyncio.sleep = no_sleep
    try:
        await example._scheduled_move(mouse, points, rnd, 0.011, 0.019,
                                      coalesced_ratio=1.8)
    finally:
        example.asyncio.sleep = original_sleep

    assert [(move[0], move[1]) for move in mouse.moves] == points
    merged = [(index, move) for index, move in enumerate(mouse.moves) if move[2].get('coalesced')]
    assert merged
    extra = sum(len(move[2]['coalesced']) for move in mouse.moves if move[2].get('coalesced'))
    assert (len(points) + extra) / len(points) == pytest.approx(1.8, abs=0.02)
    for index, (x, y, kwargs) in merged:
        assert index > 0
        previous_x, previous_y = points[index - 1]
        samples = kwargs['coalesced']
        assert len(samples) == 1
        sample_x, sample_y = samples[0]
        assert min(previous_x, x) <= sample_x <= max(previous_x, x)
        assert min(previous_y, y) <= sample_y <= max(previous_y, y)
