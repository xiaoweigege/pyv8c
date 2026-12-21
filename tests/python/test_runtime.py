"""Run the same behavioral checks used by the installed wheel verifier."""

import asyncio

from src.tests import wheel

test_isolation = wheel.check_sync
test_overrides = wheel.check_override_contracts
test_close_races = wheel.check_close
test_callbacks = wheel.check_callbacks
test_requests = wheel.check_requests
test_navigation = wheel.check_navigation
test_data_objects = wheel.check_data_objects
test_dom_events = wheel.check_dom_events
test_timers = wheel.check_timers


def test_async():
    asyncio.run(wheel.check_async())
