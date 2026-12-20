(names) => {
    function describe(obj) {
        const entries = [];
        for (const key of Reflect.ownKeys(obj)) {
            const d = Object.getOwnPropertyDescriptor(obj, key);
            if (!d) continue;
            const flags = +!d.writable * ('value' in d) + 2 * !d.enumerable + 4 * !d.configurable;
            const value = 'value' in d
                ? (typeof d.value === 'function'
                    ? ['function', flags, d.value.length, d.value.name]
                    : ['data', flags])
                : ['accessor', flags, !!d.get, !!d.set];
            entries.push([typeof key === 'symbol' ? String(key) : key, value]);
        }
        return entries;
    }
    const interfaces = Object.create(null);
    for (const name of Object.keys(names)) {
        const obj = Object.getOwnPropertyDescriptor(globalThis, name)?.value;
        if (!obj || !['object', 'function'].includes(typeof obj)) continue;
        const proto = Object.getOwnPropertyDescriptor(obj, 'prototype')?.value;
        const data = {interface: describe(obj)};
        if (proto) data.prototype = describe(proto);
        interfaces[name] = data;
    }
    for (const child of Object.keys(interfaces)) {
        const parent = names[child];
        if (!parent || interfaces[parent]) continue;
        const parentProto = Object.getPrototypeOf(globalThis[child].prototype);
        const label = Object.getOwnPropertyDescriptor(parentProto, Symbol.toStringTag)?.value;
        if (label !== parent) throw Error(child + ' unexpected parent ' + label);
        interfaces[parent] = {prototype: describe(parentProto), prototype_only: true};
    }
    interfaces.Event.instance = describe(new Event("probe"));
    const name = typeof document === 'object' ? 'Window' : 'DedicatedWorker';
    const globals = describe(globalThis);
    const root = name === 'Window' ? 'Window' : 'DedicatedWorkerGlobalScope';
    interfaces[root].instance = globals;
    if (name === 'Window') {
        interfaces.Document.instance = describe(document);
        interfaces.HTMLDocument.instance = describe(document);
        interfaces.XMLDocument.instance = describe(document.implementation.createDocument(null, "root"));
        interfaces.Location.instance = describe(location);
    }
    return {name, secure_context: isSecureContext, interfaces, global_order: globals.map(([key]) => key)};
}
