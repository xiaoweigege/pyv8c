//! Active Window time domains. A replacement may coexist with its predecessor
//! until commit. Dropping either Realm cancels precisely its own pending work.
use crate::{
    call::Session,
    data::result::{DataReply, Read},
};
use pyv8c_web::{timers::Timers, timing::TimeOrigin};
use std::collections::VecDeque;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

pub(crate) struct Timeline {
    pub window: Option<(u64, u64)>,
    pub clock: TimeOrigin,
    pub timers: Timers,
    pub reads: VecDeque<(u64, Read)>,
    last_read: bool,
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
                reads: VecDeque::new(),
                last_read: false,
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
}

// The owner cannot be blocked on the channel while JS is submitting a read.
// A nonempty FIFO therefore makes the next wait zero without another wakeup.
#[unsafe(no_mangle)]
extern "C" fn bindings_task_wait(session: &Session, realm: u32) -> u64 {
    let Some(t) = session.timelines.get(&realm) else {
        return u64::MAX;
    };
    if !t.reads.is_empty() {
        return 0;
    }
    t.timers.deadline().map_or(u64::MAX, |at| {
        at.saturating_duration_since(Instant::now()).as_nanos() as u64
    })
}

#[repr(C)]
#[derive(Default)]
struct Task {
    timer: u32,
    resolver: u64,
}
const _: () = assert!(size_of::<Task>() == 16);

impl Timeline {
    // Alternate runnable sources, never drain all reads or all zero-delay timers.
    fn select(&mut self, now: Instant, output: &mut DataReply) -> Task {
        if (self.last_read || self.reads.is_empty())
            && let Some(timer) = self.timers.begin(now)
        {
            self.last_read = false;
            return Task { timer, resolver: 0 };
        }
        if let Some((resolver, read)) = self.reads.pop_front() {
            self.last_read = true;
            *output = read.complete();
            return Task { timer: 0, resolver };
        }
        Task::default()
    }
}

#[unsafe(no_mangle)]
extern "C" fn bindings_begin_task(
    session: &mut Session,
    realm: u32,
    output: &mut DataReply,
    task: *mut Task,
) -> bool {
    crate::reply(task, || {
        Some(
            session
                .timelines
                .get_mut(&realm)?
                .select(Instant::now(), output),
        )
    })
}

#[unsafe(no_mangle)]
extern "C" fn bindings_cancel_reads(session: &mut Session, realm: u32) {
    if let Some(t) = session.timelines.get_mut(&realm) {
        t.reads.clear();
    }
}

#[unsafe(no_mangle)]
extern "C" fn bindings_discard_read(session: &mut Session, realm: u32, ticket: u64) {
    if let Some(t) = session.timelines.get_mut(&realm) {
        t.reads.retain(|(id, _)| *id != ticket);
    }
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
