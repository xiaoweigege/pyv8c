//! A read-only view of the current page buffer. No persistent aggregation
//! state, JS calls, file writes or Python callbacks on the recording path.
use super::{Plan, Record, record::Event};
use serde::Serialize;
use std::{cmp::Reverse, collections::HashMap};

#[derive(Serialize)]
struct Group<'a> {
    count: usize,
    sample: Event<'a>,
}

#[derive(Serialize)]
pub(super) struct Report<'a> {
    total: usize,
    dropped: u64,
    unimplemented: usize,
    exceptions: usize,
    probes: usize,
    group_count: usize,
    groups: Vec<Group<'a>>,
}

pub(super) fn summarize<'a>(
    plan: &'a Plan,
    page_id: u64,
    records: &'a [Record],
    dropped: u64,
    limit: Option<usize>,
) -> Report<'a> {
    let mut counts = HashMap::new();
    let mut unimplemented = 0;
    let mut exceptions = 0;
    let mut probes = 0;
    for (i, record) in records.iter().enumerate() {
        let key = record.key(plan);
        if matches!(key.route, "unimplemented" | "unimplemented_promise") {
            unimplemented += 1;
        }
        match key.outcome {
            "throw" => exceptions += 1,
            "probe" => probes += 1,
            _ => {}
        }
        counts.entry(key).or_insert((0usize, i)).0 += 1;
    }
    let group_count = counts.len();
    let mut rows: Vec<_> = counts.into_values().collect();
    let order = |&(count, first): &(usize, usize)| (Reverse(count), first);
    if let Some(n) = limit
        && n < group_count
    {
        rows.select_nth_unstable_by_key(n, order);
        rows.truncate(n);
    }
    rows.sort_unstable_by_key(order);
    Report {
        total: records.len(),
        dropped,
        unimplemented,
        exceptions,
        probes,
        group_count,
        groups: rows
            .into_iter()
            .map(|(count, first)| Group {
                count,
                sample: records[first].event(page_id, plan),
            })
            .collect(),
    }
}
