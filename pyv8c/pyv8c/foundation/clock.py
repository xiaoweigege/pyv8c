"""The clock performance entries are timed with: an epoch origin, and offsets from it."""

import random
import struct
import time

#: Blink's TimeClamper keeps one secret per renderer process; readings are
#: rounded to the resolution with a threshold drawn from it.
_CLAMPER_SECRET = random.getrandbits(63)
_TEN_LOWER_DIGITS_US = 10_000_000_000
_MASK64 = (1 << 64) - 1
_EXPONENT_BITS = 0x3FF0000000000000
_MANTISSA_MASK = 0x000FFFFFFFFFFFFF


def _new_cell():
    """Where the origin and resolution live: a ``pyv8.ClockCell`` when the extension is
    there, so ``performance.now()`` is answered in C++ without the GIL from the same
    numbers (pyv8/src/interfaces/native_members.cpp); a plain object otherwise."""
    try:
        from pyv8c import pyv8
        return pyv8.ClockCell()
    except (ImportError, AttributeError):
        class _Cell:
            origin = 0.0
            resolution = 0.0
            origin_us = 0
            resolution_us = 0
            secret = 0
        return _Cell()


def _microseconds(monotonic):
    """A ``perf_counter`` reading in whole microseconds, the unit Blink clamps in."""
    return round(monotonic * 1e6)


def _mix(value):
    """The 64-bit finalizer of MurmurHash3, as ``TimeClamper::MurmurHash3`` uses it."""
    value ^= value >> 33
    value = (value * 0xFF51AFD7ED558CCD) & _MASK64
    value ^= value >> 33
    value = (value * 0xC4CEB9FE1A85EC53) & _MASK64
    return value ^ (value >> 33)


def _fraction(hash_value):
    """``TimeClamper::ToDouble``: a uniform fraction in [0, 1) from a hash."""
    bits = (hash_value & _MANTISSA_MASK) | _EXPONENT_BITS
    return struct.unpack('<d', struct.pack('<Q', bits))[0] - 1.0


def _clamp_microseconds(microseconds, resolution_us, secret):
    """Blink's ``TimeClamper::ClampTimeResolution`` applied to an absolute time.

    Rounds *microseconds* (time since the monotonic clock's origin) up or down to
    the resolution grid, with the probability of rounding up set by the distance
    from the lower edge and a threshold seeded with *secret*.
    """
    negative = microseconds < 0
    if negative:
        microseconds = -max(-(1 << 63) + 1, microseconds)
    lower = microseconds % _TEN_LOWER_DIGITS_US
    upper = microseconds - lower
    clamped = lower - lower % resolution_us
    threshold = clamped + resolution_us * _fraction(
        _mix(((clamped ^ secret) & _MASK64)))
    if lower >= threshold:
        clamped += resolution_us
    clamped += min(upper, (1 << 63) - 1 - clamped)
    return -clamped if negative else clamped


def _milliseconds(microseconds, resolution_us, secret):
    """The clamped absolute time as ``TimeDelta::InMillisecondsF`` returns it."""
    return float(_clamp_microseconds(microseconds, resolution_us, secret)) / 1000.0


class Clock:
    """One document's timeline: an epoch a page can compare against ``Date.now()``,
    and the monotonic reading the entry offsets count from.  A navigation resets both."""

    #: Chrome reports time in whole 100-microsecond steps, and a page reads the
    #: difference: a finer clock is a fingerprint of its own.
    RESOLUTION_MS = 0.1

    def __init__(self):
        self._cell = _new_cell()
        self._secret = _CLAMPER_SECRET
        self._resolution_us = round(self.RESOLUTION_MS * 1000.0)
        self._origin_us = 0
        self._origin_ms = 0.0
        self._epoch = time.time() * 1000.0
        self._cell.secret = self._secret
        self._publish_resolution()
        self._set_origin(time.perf_counter())

    @property
    def resolution_ms(self):
        return self._resolution_us / 1000.0

    @resolution_ms.setter
    def resolution_ms(self, value):
        self._resolution_us = max(1, round(float(value) * 1000.0))
        self._publish_resolution()

    def _publish_resolution(self):
        self._cell.resolution = self._resolution_us / 1000.0
        self._cell.resolution_us = self._resolution_us
        self._origin_ms = _milliseconds(self._origin_us, self._resolution_us,
                                        self._secret)

    def _set_origin(self, seconds):
        self._origin_us = _microseconds(seconds)
        self._origin_ms = _milliseconds(self._origin_us, self._resolution_us,
                                        self._secret)
        self._cell.origin = float(seconds)
        self._cell.origin_us = self._origin_us

    @property
    def native_cell(self):
        """The cell C++ reads ``performance.now()`` from; see :func:`_new_cell`."""
        return self._cell

    def time_origin(self):
        """The epoch milliseconds ``performance.timeOrigin`` reports."""
        return self._epoch

    def now_ms(self):
        """Milliseconds since :meth:`time_origin`, at the resolution the platform has."""
        return self.at(time.perf_counter())

    def at(self, monotonic):
        """Convert a shared rendering instant to this document's timeline.

        Chromium clamps the absolute monotonic time of the reading and of the
        origin, turns each into a double of milliseconds and subtracts those:
        the difference of two such double readings is what a page sees.
        """
        elapsed = (_milliseconds(_microseconds(monotonic), self._resolution_us,
                                 self._secret) - self._origin_ms)
        return elapsed if elapsed > 0 else 0.0

    def reset(self, epoch_ms=None, *, monotonic=None):
        """Start a new timeline, as a document's navigation does.

        *monotonic* is the instant the timeline begins, for a document whose request
        was issued before it was committed: the epoch is shifted by the same amount, so
        offsets from it still line up with ``Date.now()``.
        """
        now = time.perf_counter()
        start = now if monotonic is None else float(monotonic)
        self._epoch = (time.time() * 1000.0 - (now - start) * 1000.0
                       if epoch_ms is None else float(epoch_ms))
        self._set_origin(start)


def clock_of(services):
    """The clock of the document *services* belongs to, or a shared fallback."""
    realm = getattr(services, "realm_services", services)
    performance = getattr(realm, "performance", None)
    clock = getattr(performance, "clock", None)
    return clock if clock is not None else FALLBACK


#: For callers constructed without services.  Nobody resets it, so readings from it
#: stay consistent -- the behaviour the process-wide clock used to have.
FALLBACK = Clock()
