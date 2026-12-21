//! Active Window time domains. A replacement may coexist with its predecessor
//! until commit. Dropping either Realm cancels precisely its own pending work.
use crate::call::Session;
use pyv8c_web::{timers::Timers, timing::TimeOrigin};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

pub(crate) struct Timeline {
    pub window: Option<(u64, u64)>,
    pub clock: TimeOrigin,
    pub timers: Timers,
    pub object_urls: pyv8c_web::values::ObjectUrls,
}

#[unsafe(no_mangle)]
extern "C" fn bindings_open_timeline(session: &mut Session, elapsed_ns: u64) -> u32 {
    static NEXT_REALM: AtomicU32 = AtomicU32::new(1);
    catch_unwind(AssertUnwindSafe(|| {
        let realm = NEXT_REALM
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .ok()?;
        session.timelines.insert(
            realm,
            Timeline {
                window: None,
                clock: TimeOrigin::capture(Duration::from_nanos(elapsed_ns))?,
                timers: Timers::default(),
                object_urls: Default::default(),
            },
        );
        Some(realm)
    }))
    .ok()
    .flatten()
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
extern "C" fn bindings_close_timeline(session: &mut Session, realm: u32) {
    session.timelines.remove(&realm);
    session.data.retire(realm);
}

// Only the owner reads or mutates timers. The returned duration crosses the
// DLL boundary, never an Instant or an address into the timer queue.
#[unsafe(no_mangle)]
extern "C" fn bindings_timer_wait(session: &Session, realm: u32) -> u64 {
    session
        .timelines
        .get(&realm)
        .and_then(|t| t.timers.deadline())
        .map_or(u64::MAX, |at| {
            at.saturating_duration_since(Instant::now()).as_nanos() as u64
        })
}

#[unsafe(no_mangle)]
extern "C" fn bindings_begin_timer(session: &mut Session, realm: u32) -> u32 {
    let Some(timeline) = session.timelines.get_mut(&realm) else {
        return 0;
    };
    timeline.timers.begin(Instant::now()).unwrap_or(0)
}

#[unsafe(no_mangle)]
extern "C" fn bindings_discard_timer(session: &mut Session, realm: u32, id: u32) {
    if let Some(timeline) = session.timelines.get_mut(&realm) {
        timeline.timers.cancel(id);
    }
}

#[unsafe(no_mangle)]
extern "C" fn bindings_finish_timer(session: &mut Session, realm: u32, completed: bool) -> bool {
    session
        .timelines
        .get_mut(&realm)
        .is_some_and(|timeline| timeline.timers.finish(completed))
}
