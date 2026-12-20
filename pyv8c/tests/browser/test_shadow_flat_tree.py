"""Flat tree: unassigned light children render nothing, slots render assigned nodes."""
from pyv8c.async_api import Browser


async def test_unassigned_light_children_have_no_computed_style():
    browser = (await Browser(real_network=False, stub_logging='off').__aenter__())
    try:
        page = browser.new_profile().new_page()
        await page.set_content('<body></body>', url='https://example.test/', wait_until="commit")
        assert page.evaluate('''(() => {
            const bodyRoot = document.body.attachShadow({mode: 'closed'});
            const host = document.createElement('div');
            document.body.appendChild(host);
            const hostRoot = host.attachShadow({mode: 'closed'});
            const span = document.createElement('span');
            span.style.color = 'accentcolor';
            hostRoot.appendChild(span);
            const own = document.createElement('span');
            own.style.color = 'red';
            own.textContent = 'x';
            bodyRoot.appendChild(own);
            const listed = getComputedStyle(span);
            const ownStyle = getComputedStyle(own);
            return [getComputedStyle(host).color, getComputedStyle(host).display,
                    listed.color, listed.display, listed.length, listed.getPropertyValue('color'),
                    span.getClientRects().length, ownStyle.color, own.getClientRects().length,
                    document.body.getBoundingClientRect().height > 0];
        })()''') == ['', '', '', '', 480, '', 0, 'rgb(255, 0, 0)', 1, True]
    finally:
        (await browser.close())


async def test_slots_assign_named_and_default_light_children():
    browser = (await Browser(real_network=False, stub_logging='off').__aenter__())
    try:
        page = browser.new_profile().new_page()
        await page.set_content('<body></body>', url='https://example.test/', wait_until="commit")
        assert page.evaluate('''(() => {
            const host = document.createElement('div');
            document.body.appendChild(host);
            const root = host.attachShadow({mode: 'open'});
            const wrap = document.createElement('div');
            wrap.style.color = 'green';
            root.appendChild(wrap);
            const namedSlot = document.createElement('slot');
            namedSlot.name = 'a';
            wrap.appendChild(namedSlot);
            const defaultSlot = document.createElement('slot');
            wrap.appendChild(defaultSlot);
            const named = document.createElement('span');
            named.setAttribute('slot', 'a');
            named.textContent = 'A';
            const plain = document.createElement('span');
            plain.textContent = 'B';
            const missing = document.createElement('span');
            missing.setAttribute('slot', 'missing');
            missing.textContent = 'C';
            host.append(named, plain, missing);
            const fallback = document.createElement('span');
            fallback.textContent = 'fallback';
            const unused = document.createElement('slot');
            unused.name = 'empty';
            unused.appendChild(fallback);
            root.appendChild(unused);
            const emptySlot = document.createElement('slot');
            root.appendChild(emptySlot);
            return [named.assignedSlot === namedSlot, plain.assignedSlot === defaultSlot,
                    missing.assignedSlot === null, namedSlot.name, namedSlot.getAttribute('name'),
                    namedSlot.assignedNodes().length, defaultSlot.assignedNodes().length === 1
                        && defaultSlot.assignedNodes()[0] === plain,
                    namedSlot.assignedElements()[0] === named,
                    unused.assignedNodes().length, unused.assignedElements().length,
                    getComputedStyle(named).color, getComputedStyle(plain).color,
                    getComputedStyle(missing).color, getComputedStyle(fallback).color,
                    named.getClientRects().length, plain.getClientRects().length,
                    missing.getClientRects().length, fallback.getClientRects().length,
                    namedSlot.getClientRects().length, getComputedStyle(namedSlot).display];
        })()''') == [True, True, True, 'a', 'a', 1, True, True, 0, 0,
                        'rgb(0, 128, 0)', 'rgb(0, 128, 0)', '', 'rgb(0, 0, 0)',
                        1, 1, 0, 1, 0, 'contents']
    finally:
        (await browser.close())


async def test_slot_assignment_across_nested_shadow_hosts():
    browser = (await Browser(real_network=False, stub_logging='off').__aenter__())
    try:
        page = browser.new_profile().new_page()
        await page.set_content('<body></body>', url='https://example.test/', wait_until="commit")
        assert page.evaluate('''(() => {
            const host = document.createElement('div');
            document.body.appendChild(host);
            const root = host.attachShadow({mode: 'open'});
            const outer = document.createElement('slot');
            outer.name = 'x';
            root.appendChild(outer);
            const innerSlot = document.createElement('slot');
            innerSlot.setAttribute('slot', 'x');
            host.appendChild(innerSlot);
            const nestedHost = document.createElement('div');
            root.appendChild(nestedHost);
            const nestedRoot = nestedHost.attachShadow({mode: 'open'});
            const nestedSlot = document.createElement('slot');
            nestedRoot.appendChild(nestedSlot);
            const leaf = document.createElement('span');
            leaf.textContent = 'leaf';
            nestedHost.appendChild(leaf);
            const plain = outer.assignedNodes();
            const flat = outer.assignedNodes({flatten: true});
            return [plain.length === 1 && plain[0] === innerSlot,
                    innerSlot.assignedSlot === outer,
                    flat.length === 1 && flat[0] === innerSlot,
                    innerSlot.assignedNodes().length,
                    nestedSlot.assignedSlot === null,
                    nestedSlot.assignedNodes().length === 1
                        && nestedSlot.assignedNodes()[0] === leaf,
                    nestedSlot.assignedElements()[0] === leaf,
                    leaf.assignedSlot === nestedSlot];
        })()''') == [True, True, True, 0, True, True, True, True]
    finally:
        (await browser.close())


async def test_slotted_content_inherits_from_shadow_tree_parent():
    browser = (await Browser(real_network=False, stub_logging='off').__aenter__())
    try:
        page = browser.new_profile().new_page()
        await page.set_content('<body></body>', url='https://example.test/', wait_until="commit")
        assert page.evaluate('''(() => {
            const host = document.createElement('div');
            host.style.color = 'blue';
            document.body.appendChild(host);
            const root = host.attachShadow({mode: 'open'});
            const wrap = document.createElement('div');
            wrap.style.color = 'green';
            root.appendChild(wrap);
            wrap.appendChild(document.createElement('slot'));
            const light = document.createElement('span');
            light.textContent = 'x';
            light.style.display = 'block';
            light.style.width = '40px';
            light.style.height = '12px';
            host.appendChild(light);
            const rect = light.getBoundingClientRect();
            return [getComputedStyle(light).color, rect.width, rect.height];
        })()''') == ['rgb(0, 128, 0)', 40, 12]
    finally:
        (await browser.close())
