//! Owner-only timers. A queued task still needs to claim its registration.
use crate::error::ErrorCode;
use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[derive(Default)]
pub(crate) struct Timers {
    origins: HashMap<u64, (Instant, f64)>,
    deadlines: BTreeSet<(Instant, u32)>,
    entries: HashMap<u32, Timer>,
    last: u32,
    nesting: u8,
}
struct Timer {
    realm: u64,
    due: Instant,
    repeat: bool,
    delay: u32,
    level: u8,
}
impl Timer {
    fn schedule(&mut self, now: Instant) {
        self.level = self.level.saturating_add(1);
        let minimum = if self.level > 6 { 4 } else { 0 };
        self.due = now + Duration::from_millis(self.delay.max(minimum).into());
    }
}
#[repr(C)]
#[derive(Default)]
pub struct Reply {
    pub realm: u64,
    pub wait: u64,
    pub time: f64,
    pub id: u32,
    pub repeat: u32,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<Reply>() == 32 && align_of::<Reply>() == 8);
    assert!(offset_of!(Reply, realm) == 0 && offset_of!(Reply, wait) == 8);
    assert!(offset_of!(Reply, time) == 16 && offset_of!(Reply, id) == 24);
    assert!(offset_of!(Reply, repeat) == 28);
};
command_tags!(TimerOp:u32 {Register=0,Retire=1,Now=2,Origin=3,Timeout=4,Interval=5,Clear=6,Wait=7,Pop=8,Claim=9,Finish=10});
impl Timers {
    pub fn command(&mut self, op: u32, realm: u64, arg: u32) -> Result<Reply, ErrorCode> {
        let now = Instant::now();
        let mut out = Reply::default();
        use TimerOp::*;
        let op = TimerOp::try_from(op)?;
        match op {
            Register => {
                self.origins.insert(
                    realm,
                    (
                        now,
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs_f64()
                            * 1000.,
                    ),
                );
            }
            Retire => {
                self.origins.remove(&realm);
                self.entries.retain(|id, t| {
                    if t.realm == realm {
                        self.deadlines.remove(&(t.due, *id));
                        false
                    } else {
                        true
                    }
                });
            }
            Now | Origin => {
                let (start, origin) = self.origins.get(&realm).ok_or(ErrorCode::StaleDocument)?;
                out.time = if op == Now {
                    now.duration_since(*start).as_secs_f64() * 1000.
                } else {
                    *origin
                };
            }
            Timeout | Interval => {
                if !self.origins.contains_key(&realm) {
                    return Err(ErrorCode::StaleDocument);
                }
                self.last = self
                    .last
                    .checked_add(1)
                    .filter(|id| *id <= i32::MAX as u32)
                    .ok_or(ErrorCode::Overflow)?;
                let mut t = Timer {
                    realm,
                    due: now,
                    repeat: op == Interval,
                    delay: (arg as i32).max(0) as u32,
                    level: self.nesting,
                };
                t.schedule(now);
                self.deadlines.insert((t.due, self.last));
                self.entries.insert(self.last, t);
                out.id = self.last;
            }
            Clear => {
                if self.entries.get(&arg).is_some_and(|t| t.realm == realm) {
                    let t = self.entries.remove(&arg).unwrap();
                    self.deadlines.remove(&(t.due, arg));
                    out.id = arg;
                }
            }
            Wait => {
                out.wait = self.deadlines.first().map_or(u64::MAX, |(due, _)| {
                    due.saturating_duration_since(now).as_nanos() as u64
                })
            }
            Pop => {
                if let Some(&(due, id)) = self.deadlines.first()
                    && due <= now
                {
                    self.deadlines.pop_first();
                    out.id = id;
                    out.realm = self.entries[&id].realm;
                }
            }
            Claim => {
                if let Some(t) = self.entries.get(&arg)
                    && t.realm == realm
                {
                    out.id = arg;
                    self.nesting = t.level;
                    out.repeat = t.repeat.into();
                    if !t.repeat {
                        self.entries.remove(&arg);
                    }
                }
            }
            Finish => {
                self.nesting = 0;
                if let Some(t) = self.entries.get_mut(&arg) {
                    t.schedule(now);
                    self.deadlines.insert((t.due, arg));
                }
            }
        }
        Ok(out)
    }
}
