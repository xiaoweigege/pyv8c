//! Owner-side operation tickets. No task queue, waiter, callback or I/O here.
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::time::Instant;

use crate::error::ErrorCode;
use crate::runtime::lifecycle::{DocumentToken, Handle, ObjectGraph, ObjectKind};

type Result<T> = std::result::Result<T, ErrorCode>;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct OperationHandle {
    pub runtime: u64,
    pub id: u64,
}
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationKind {
    Embedder = 1,
    Resource = 2,
}
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationState {
    Pending = 0,
    Completed = 1,
    Failed = 2,
    Cancelled = 3,
}
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelReason {
    None = 0,
    Explicit = 1,
    OwnerClosed = 2,
    DocumentReplaced = 3,
    Deadline = 4,
    RuntimeClosed = 5,
}

pub struct Submission {
    pub target: Handle,
    pub document: Option<DocumentToken>,
    pub deadline_ns: u64,
    pub kind: OperationKind,
    pub label: String,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct OperationInfo {
    pub operation: OperationHandle,
    pub target: Handle,
    pub document: DocumentToken,
    pub deadline_ns: u64,
    pub kind: u32,
    pub state: u32,
    pub reason: u32,
    pub error: i32,
}
#[repr(C)]
#[derive(Default, Debug)]
pub struct OperationStats {
    pub submitted: u64,
    pub pending: u64,
    pub terminal: u64,
    pub consumed: u64,
}

const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<OperationHandle>() == 16 && align_of::<OperationHandle>() == 8);
    assert!(offset_of!(OperationHandle, runtime) == 0 && offset_of!(OperationHandle, id) == 8);
    assert!(size_of::<OperationInfo>() == 96 && align_of::<OperationInfo>() == 8);
    assert!(offset_of!(OperationInfo, operation) == 0 && offset_of!(OperationInfo, target) == 16);
    assert!(
        offset_of!(OperationInfo, document) == 32 && offset_of!(OperationInfo, deadline_ns) == 72
    );
    assert!(offset_of!(OperationInfo, kind) == 80 && offset_of!(OperationInfo, state) == 84);
    assert!(offset_of!(OperationInfo, reason) == 88 && offset_of!(OperationInfo, error) == 92);
    assert!(size_of::<OperationStats>() == 32 && align_of::<OperationStats>() == 8);
    assert!(offset_of!(OperationStats, submitted) == 0 && offset_of!(OperationStats, pending) == 8);
    assert!(
        offset_of!(OperationStats, terminal) == 16 && offset_of!(OperationStats, consumed) == 24
    );
    assert!(size_of::<OperationKind>() == 4 && size_of::<OperationState>() == 4);
    assert!(size_of::<CancelReason>() == 4);
};
enum Outcome {
    Pending,
    Completed(Vec<u8>),
    Failed { error: i32, data: Vec<u8> },
    Cancelled(CancelReason),
}
struct Record {
    operation: OperationHandle,
    target: Handle,
    document: Option<DocumentToken>,
    deadline_ns: u64,
    kind: OperationKind,
    label: String,
    outcome: Outcome,
}
pub struct TakenOperation {
    pub info: OperationInfo,
    pub label: String,
    pub data: Vec<u8>,
}
pub struct OperationStore {
    pub(crate) start: Instant,
    next_id: u64,
    records: HashMap<u64, Record>,
    deadlines: BTreeSet<(u64, u64)>,
    ready: VecDeque<u64>,
}
impl Default for OperationStore {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            next_id: 0,
            records: HashMap::new(),
            deadlines: Default::default(),
            ready: Default::default(),
        }
    }
}
impl Record {
    fn snapshot(&self) -> OperationInfo {
        let (state, reason, error) = match &self.outcome {
            Outcome::Pending => (OperationState::Pending, CancelReason::None, 0),
            Outcome::Completed(_) => (OperationState::Completed, CancelReason::None, 0),
            Outcome::Failed { error, .. } => (OperationState::Failed, CancelReason::None, *error),
            Outcome::Cancelled(reason) => (OperationState::Cancelled, *reason, reason.status()),
        };
        OperationInfo {
            operation: self.operation,
            target: self.target,
            document: self.document.unwrap_or_default(),
            deadline_ns: self.deadline_ns,
            kind: self.kind as u32,
            state: state as u32,
            reason: reason as u32,
            error,
        }
    }
    fn pending(&self) -> bool {
        matches!(self.outcome, Outcome::Pending)
    }
    fn invalid_reason(&self, graph: &ObjectGraph, now: u64) -> Option<CancelReason> {
        if self.deadline_ns != 0 && now >= self.deadline_ns {
            return Some(CancelReason::Deadline);
        }
        if graph.info(self.target).is_err() {
            return Some(CancelReason::OwnerClosed);
        }
        if self
            .document
            .is_some_and(|token| graph.validate(token).is_err())
        {
            return Some(CancelReason::DocumentReplaced);
        }
        None
    }
}
impl CancelReason {
    fn status(self) -> i32 {
        match self {
            Self::None | Self::Explicit => 0,
            Self::OwnerClosed | Self::RuntimeClosed => ErrorCode::Closed as i32,
            Self::DocumentReplaced => ErrorCode::StaleDocument as i32,
            Self::Deadline => ErrorCode::TimedOut as i32,
        }
    }
}
impl OperationStore {
    /// Absolute deadline domain: elapsed monotonic nanoseconds in this Runtime.
    pub fn now_ns(&self) -> u64 {
        self.start.elapsed().as_nanos().min(u64::MAX as u128) as u64
    }
    fn lookup(&self, graph: &ObjectGraph, handle: OperationHandle) -> Result<&Record> {
        if handle.runtime != graph.identity() || handle.id == 0 || handle.id > self.next_id {
            return Err(ErrorCode::UnknownObject);
        }
        self.records.get(&handle.id).ok_or(ErrorCode::Closed)
    }
    pub fn submit(
        &mut self,
        graph: &ObjectGraph,
        input: Submission,
        now: u64,
    ) -> Result<OperationHandle> {
        let target = graph.info(input.target)?;
        if target.kind == ObjectKind::Document as u32 {
            return Err(ErrorCode::InvalidArgument);
        }
        if let Some(token) = input.document {
            if token.page != input.target {
                return Err(ErrorCode::InvalidArgument);
            }
            graph.validate(token)?;
        }
        if input.deadline_ns != 0 && now >= input.deadline_ns {
            return Err(ErrorCode::TimedOut);
        }
        let id = self.next_id.checked_add(1).ok_or(ErrorCode::Overflow)?;
        let handle = OperationHandle {
            runtime: graph.identity(),
            id,
        };
        let record = Record {
            operation: handle,
            target: input.target,
            document: input.document,
            deadline_ns: input.deadline_ns,
            kind: input.kind,
            label: input.label,
            outcome: Outcome::Pending,
        };
        if record.deadline_ns != 0 {
            self.deadlines.insert((record.deadline_ns, id));
        }
        self.records.insert(id, record);
        self.next_id = id;
        Ok(handle)
    }
    fn settle(&mut self, id: u64, outcome: Outcome) {
        let record = self.records.get_mut(&id).unwrap();
        debug_assert!(record.pending());
        if record.deadline_ns != 0 {
            self.deadlines.remove(&(record.deadline_ns, id));
        }
        record.outcome = outcome;
        self.ready.push_back(id);
    }
    pub fn notify_terminal(&mut self, op: OperationHandle) {
        self.ready.push_back(op.id);
    }
    pub fn pop_ready(&mut self) -> Option<u64> {
        self.ready.pop_front()
    }
    pub fn expire(&mut self, now: u64) -> u64 {
        let mut changed = 0;
        while let Some(&(due, id)) = self.deadlines.first() {
            if due > now {
                break;
            }
            self.settle(id, Outcome::Cancelled(CancelReason::Deadline));
            changed += 1;
        }
        changed
    }
    // Only lifecycle mutations need to revalidate ownership.
    pub fn reconcile(&mut self, graph: &ObjectGraph, now: u64) -> u64 {
        let invalid: Vec<_> = self
            .records
            .values()
            .filter(|r| r.pending())
            .filter_map(|r| {
                r.invalid_reason(graph, now)
                    .map(|reason| (r.operation.id, reason))
            })
            .collect();
        let count = invalid.len();
        for (id, reason) in invalid {
            self.settle(id, Outcome::Cancelled(reason));
        }
        count as u64
    }
    pub fn cancel_all(&mut self, graph: &ObjectGraph, now: u64) {
        self.reconcile(graph, now);
        let pending: Vec<_> = self
            .records
            .values()
            .filter(|r| r.pending())
            .map(|r| r.operation.id)
            .collect();
        for id in pending {
            self.settle(id, Outcome::Cancelled(CancelReason::RuntimeClosed));
        }
    }
    fn refresh(
        &mut self,
        graph: &ObjectGraph,
        handle: OperationHandle,
        now: u64,
    ) -> Result<&Record> {
        let record = self.lookup(graph, handle)?;
        if record.pending()
            && let Some(reason) = record.invalid_reason(graph, now)
        {
            self.settle(handle.id, Outcome::Cancelled(reason));
        }
        Ok(&self.records[&handle.id])
    }
    pub fn kind(&self, graph: &ObjectGraph, handle: OperationHandle) -> Result<OperationKind> {
        Ok(self.lookup(graph, handle)?.kind)
    }
    pub fn set_socket_deadline(
        &mut self,
        graph: &ObjectGraph,
        handle: OperationHandle,
        deadline: u64,
    ) -> Result<()> {
        self.lookup(graph, handle)?;
        let record = self.records.get_mut(&handle.id).unwrap();
        if !record.pending() {
            return Err(ErrorCode::Closed);
        }
        if record.deadline_ns != 0 {
            self.deadlines.remove(&(record.deadline_ns, handle.id));
        }
        if deadline != 0 {
            self.deadlines.insert((deadline, handle.id));
        }
        record.deadline_ns = deadline;
        Ok(())
    }
    pub fn pending(
        &mut self,
        graph: &ObjectGraph,
        handle: OperationHandle,
        now: u64,
    ) -> Result<bool> {
        Ok(self.refresh(graph, handle, now)?.pending())
    }
    pub fn info(
        &mut self,
        graph: &ObjectGraph,
        handle: OperationHandle,
        now: u64,
    ) -> Result<OperationInfo> {
        Ok(self.refresh(graph, handle, now)?.snapshot())
    }
    pub fn finish(
        &mut self,
        graph: &ObjectGraph,
        handle: OperationHandle,
        error: i32,
        data: impl Into<Vec<u8>>,
        now: u64,
    ) -> Result<()> {
        if !self.refresh(graph, handle, now)?.pending() {
            return Err(ErrorCode::AlreadySettled);
        }
        // Snapshot before the terminal transition; a second completion cannot
        // replace the first payload or diagnostic outcome.
        let data = data.into();
        let outcome = if error == 0 {
            Outcome::Completed(data)
        } else {
            Outcome::Failed { error, data }
        };
        self.settle(handle.id, outcome);
        Ok(())
    }
    pub fn cancel(&mut self, graph: &ObjectGraph, handle: OperationHandle, now: u64) -> Result<()> {
        if !self.refresh(graph, handle, now)?.pending() {
            return Err(ErrorCode::AlreadySettled);
        }
        self.settle(handle.id, Outcome::Cancelled(CancelReason::Explicit));
        Ok(())
    }
    pub fn take(
        &mut self,
        graph: &ObjectGraph,
        handle: OperationHandle,
        now: u64,
        runtime_closed: bool,
    ) -> Result<TakenOperation> {
        let info = self.info(graph, handle, now)?;
        if self.records[&handle.id].pending() {
            return Err(ErrorCode::Pending);
        }
        let record = self.records.remove(&handle.id).unwrap();
        // Completion and delivery are different boundaries. Keep terminal state
        // immutable, but discard stale payloads and release the record on take.
        if !matches!(record.outcome, Outcome::Cancelled(_)) {
            if runtime_closed {
                return Err(ErrorCode::Closed);
            }
            if let Some(reason) = record.invalid_reason(graph, now) {
                return Err(match reason {
                    CancelReason::Deadline => ErrorCode::TimedOut,
                    CancelReason::DocumentReplaced => ErrorCode::StaleDocument,
                    _ => ErrorCode::Closed,
                });
            }
        }
        Ok(TakenOperation {
            info,
            label: record.label,
            data: match record.outcome {
                Outcome::Completed(data) | Outcome::Failed { data, .. } => data,
                Outcome::Cancelled(_) => vec![],
                Outcome::Pending => unreachable!("pending result cannot be consumed"),
            },
        })
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.deadlines.first().map(|&(due, _)| due)
    }
    pub fn stats(&self) -> OperationStats {
        let pending = self.records.values().filter(|r| r.pending()).count() as u64;
        OperationStats {
            submitted: self.next_id,
            pending,
            terminal: self.records.len() as u64 - pending,
            consumed: self.next_id - self.records.len() as u64,
        }
    }
}

#[cfg(test)]
mod tests;
