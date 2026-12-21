use super::{Config, Plan, identity};

// Index order matches TraceProperty::Kind in trace.h.
pub(super) const PROBES: [&str; 6] = ["has", "descriptor", "get", "set", "define", "delete"];

pub(super) fn properties(config: &Config, plan: &Plan) -> Vec<u8> {
    if config.mode != super::Mode::Deep || !matches(&config.routes, "property") {
        return Vec::new();
    }
    let mut mask = 0;
    for (bit, kind) in PROBES.iter().enumerate() {
        if matches(&config.events, kind) {
            mask |= 1 << bit;
        }
    }
    if mask == 0 {
        return Vec::new();
    }
    plan.interfaces
        .iter()
        .map(|row| {
            if matches(&config.interfaces, plan.name(row.name)) {
                mask
            } else {
                0
            }
        })
        .collect()
}

// Anchored, case-sensitive URL glob. '?' consumes a Unicode scalar, including
// a query delimiter. A '*' backtracks by one scalar without recursive calls.
fn glob(mut pattern: &str, mut input: &str) -> bool {
    let mut star = None;
    while let Some(c) = input.chars().next() {
        let next = pattern.chars().next();
        if next == Some('*') {
            pattern = &pattern[1..];
            star = Some((pattern, input));
        } else if next == Some('?') || next == Some(c) {
            pattern = &pattern[next.unwrap().len_utf8()..];
            input = &input[c.len_utf8()..];
        } else if let Some((suffix, start)) = star {
            pattern = suffix;
            input = &start[start.chars().next().unwrap().len_utf8()..];
            star = (!input.is_empty()).then_some((suffix, input));
        } else {
            return false;
        }
    }
    pattern.trim_matches('*').is_empty()
}

fn matches(items: &[String], name: &str) -> bool {
    items.is_empty() || items.iter().any(|s| s == name)
}

// Bits match TraceInput.target. A call without new fails before override lookup.
// Only filtered pages allocate this table. The shared IDL plan is immutable.
pub(super) fn slots(config: &Config, plan: &Plan) -> Vec<u8> {
    if config.interfaces.is_empty() && config.events.is_empty() && config.routes.is_empty() {
        return Vec::new();
    }
    let alternatives = (u8::from(matches(&config.routes, "python_override")) << 1)
        | (u8::from(matches(&config.routes, "fixed_override")) << 2)
        | (u8::from(matches(&config.routes, "illegal_constructor")) << 3);
    (0..plan.slots.len())
        .map(|i| {
            let (interface, _, kind, route) = identity(plan, i, 0);
            if matches(&config.interfaces, interface) && matches(&config.events, kind) {
                alternatives | u8::from(matches(&config.routes, route))
            } else {
                0
            }
        })
        .collect()
}

pub(super) fn script(patterns: &[String], source: &str) -> bool {
    patterns.is_empty() || (!source.is_empty() && patterns.iter().any(|p| glob(p, source)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script_urls() {
        assert!(glob("*/?.js?v=*", "https://local/猫.js?v=3"));
        assert!(glob("**/*x*y", "a/xxxy"));
        assert!(!glob("*/a.js", "https://local/a.js?v=1"));
        assert!(!glob("*/a.js", "https://local/A.js"));
        assert!(!script(&["*".into()], ""));
    }
}
