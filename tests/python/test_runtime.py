"""Run the same behavioral checks used by the installed wheel verifier."""

import asyncio

from src.tests import wheel

test_isolation = wheel.check_sync
test_overrides = wheel.check_override_contracts
test_close_races = wheel.check_close
test_callbacks = wheel.check_callbacks
test_requests = wheel.check_requests
test_navigation = wheel.check_navigation
test_timers = wheel.check_timers


def test_async():
    asyncio.run(wheel.check_async())
