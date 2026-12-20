//! Owner-side association of transport, page ticket and document completion.
use super::*;
use crate::navigation::{Command, Decision, FrameUpdate, Plan, Response};
use crate::scheduler::operations::OperationState;

struct Ticket {
    operation: OperationHandle,
    address: String,
    realm: u64,
    sequence: u64,
    request: u64,
    committed: bool,
}
#[derive(Default)]
pub(super) struct Journeys {
    pending: Option<Ticket>,
    loading: HashMap<u64, Ticket>,
    frames: HashMap<u64, (u64, u64)>,
}
impl State {
    pub fn reconcile_frames(
        &mut self,
        parent: u64,
        nodes: &[u64],
    ) -> Result<Vec<FrameUpdate>, ErrorCode> {
        let mut unique = std::collections::HashSet::new();
        let mut retire = Vec::new();
        let mut create = Vec::new();
        let mut publish = std::collections::BTreeSet::new();
        let mut start = Vec::new();

        for &node in nodes {
            if !unique.insert(node) {
                continue;
            }
            let old = self.navigation.lookup(node);
            let current_dom_parent = self.dom.node(node).map_or(0, |n| n.parent);
            let connected_here = parent != 0
                && self
                    .dom
                    .frame_position(parent, node, |id| self.navigation.is_attached(id))
                    .is_some();
            if old.realm != 0
                && old.parent == parent
                && self.navigation.container_parent(node) == current_dom_parent
                && connected_here
            {
                publish.insert(parent);
                continue;
            }
            if old.realm != 0 {
                let plan = self.navigate(old.parent, Command::RetireFrame(node))?;
                if plan.decision == Decision::RetireFrame {
                    publish.insert(plan.parent);
                    retire.push(FrameUpdate::Retire(plan));
                }
            }
            if connected_here {
                let plan = self
                    .navigation
                    .prepare_child_candidate(&self.dom, parent, node)?;
                if matches!(plan.decision, Decision::Create(_)) {
                    create.push(FrameUpdate::Create(plan));
                    start.push(node);
                    publish.insert(parent);
                }
            }
        }

        if parent != 0 {
            self.navigation.reorder_children(&self.dom, parent);
        }
        retire.extend(create);
        retire.extend(publish.into_iter().map(FrameUpdate::Publish));
        retire.extend(start.into_iter().map(FrameUpdate::Start));
        Ok(retire)
    }

    pub fn frame_realm(&self, node: u64) -> u64 {
        let frame = self.navigation.lookup(node);
        if frame.realm != 0
            && self.dom.connected(node)
            && self
                .dom
                .node(node)
                .is_ok_and(|n| self.dom.active_document(frame.parent) == Some(n.document))
        {
            frame.realm
        } else {
            0
        }
    }
    pub fn retire_failed_frame(
        &mut self,
        node: u64,
        realm: u64,
        sequence: u64,
    ) -> Result<Option<Plan>, ErrorCode> {
        let current = self.navigation.lookup(node);
        // A timeout clears pending. Never take a successor's transport.
        if current.realm != realm
            || (current.sequence != 0 && current.sequence != sequence)
            || self
                .journeys
                .frames
                .get(&node)
                .is_some_and(|(seq, _)| *seq != sequence)
        {
            return Ok(None);
        }
        self.navigate(realm, Command::RetireFrame(node)).map(Some)
    }
    pub fn close_children(&mut self, realm: u64) -> Result<Vec<Plan>, ErrorCode> {
        self.navigation
            .retire_children_order(realm)
            .into_iter()
            .map(|(node, _realm)| self.navigate(0, Command::RetireFrame(node)))
            .collect()
    }
    pub fn document_deadline(&self, deadline: u64) -> Result<u64, ErrorCode> {
        if deadline != 0 {
            return Ok(deadline);
        }
        self.operation_now_ns()
            .checked_add(30_000_000_000)
            .ok_or(ErrorCode::Overflow)
    }
    pub fn navigate(&mut self, realm: u64, command: Command<'_>) -> Result<Plan, ErrorCode> {
        let reset = matches!(command, Command::Reset);
        let frame = match &command {
            Command::Frame(node, _) => Some(*node),
            _ => None,
        };
        let retire = match &command {
            Command::RetireFrame(node) => Some(*node),
            _ => None,
        };
        let now = self.operation_now_ns();
        let mut plan =
            self.navigation
                .apply(&self.dom, &mut self.documents, realm, command, now)?;
        if reset {
            plan.cancel = self.supersede();
        }
        if let Some(node) = frame
            && plan.decision != Decision::Ignore
        {
            plan.cancel = self.release_frame(node, 0);
        }
        if let Some(node) = retire
            && plan.decision == Decision::RetireFrame
        {
            plan.cancel = self.release_frame(node, 0);
        }
        Ok(plan)
    }
    pub fn receive_navigation(
        &mut self,
        realm: u64,
        node: u64,
        sequence: u64,
        error: i32,
        response: Response<'_>,
    ) -> Result<Plan, ErrorCode> {
        if node == 0 {
            return Ok(self.advance_navigation(sequence, error, Some(response)));
        }
        self.release_frame(node, sequence);
        self.navigate(realm, Command::Received(sequence, response))
    }
    pub fn navigation_pending(&self) -> bool {
        self.journeys.pending.is_some()
    }
    pub fn submit_navigation(
        &mut self,
        page: Handle,
        realm: u64,
        url: &str,
        deadline: u64,
    ) -> Result<(Plan, OperationHandle, OperationPort, Arc<OperationWaiter>), ErrorCode> {
        let operation = self.submit_operation(Submission {
            target: page,
            document: None,
            deadline_ns: deadline,
            kind: crate::scheduler::operations::OperationKind::Embedder,
            label: String::new(),
        })?;
        let (port, waiter) = match self.watch_operation(operation) {
            Ok(handles) => handles,
            Err(error) => {
                let _ = self.cancel_operation(operation);
                let _ = self.take_operation(operation);
                return Err(error);
            }
        };
        let plan = self.start_navigation(realm, url, deadline, operation)?;
        Ok((plan, operation, port, waiter))
    }
    fn start_navigation(
        &mut self,
        realm: u64,
        url: &str,
        deadline: u64,
        operation: OperationHandle,
    ) -> Result<Plan, ErrorCode> {
        let mut plan = match self.navigate(realm, Command::Navigate(url, deadline)) {
            Ok(plan) => plan,
            Err(e) => {
                let _ = self.cancel_operation(operation);
                return Err(e);
            }
        };
        plan.cancel = self.supersede();
        self.journeys.pending = Some(Ticket {
            operation,
            address: url.into(),
            realm,
            sequence: plan.sequence,
            request: 0,
            committed: false,
        });
        Ok(plan)
    }
    fn supersede(&mut self) -> u64 {
        if let Some(old) = self.journeys.pending.take() {
            let _ = self.cancel_operation(old.operation);
            old.request
        } else {
            0
        }
    }
    pub fn bind_transport(&mut self, node: u64, sequence: u64, request: u64) -> Plan {
        let mut plan = Plan::default();
        if node != 0 {
            if self.navigation.lookup(node).sequence == sequence {
                self.journeys.frames.insert(node, (sequence, request));
            } else {
                plan.cancel = request;
            }
        } else if let Some(t) = self
            .journeys
            .pending
            .as_mut()
            .filter(|t| t.sequence == sequence)
        {
            t.request = request;
        } else {
            plan.cancel = request;
        }
        plan
    }
    pub fn release_frame(&mut self, node: u64, seq: u64) -> u64 {
        if self
            .journeys
            .frames
            .get(&node)
            .is_some_and(|(s, _)| seq == 0 || seq == *s)
        {
            self.journeys.frames.remove(&node).unwrap().1
        } else {
            0
        }
    }
    pub fn bind_navigation_document(&mut self, sequence: u64, realm: u64) {
        if let Some(ticket) = self.journeys.loading.get_mut(&sequence) {
            ticket.realm = realm;
            ticket.committed = true;
        }
    }
    pub fn settle_document(&mut self, realm: u64, error: i32) {
        if let Some(ticket) = self
            .journeys
            .loading
            .values()
            .find(|t| t.committed && t.realm == realm)
        {
            self.finish_navigation(ticket.sequence, error);
        }
    }
    pub fn finish_navigation(&mut self, seq: u64, error: i32) {
        if let Some(t) = self.journeys.loading.remove(&seq) {
            let _ = self.finish_operation(
                t.operation,
                error,
                if error == 0 {
                    t.address.into_bytes()
                } else {
                    vec![]
                },
            );
        }
    }
    pub fn advance_navigation(
        &mut self,
        seq: u64,
        error: i32,
        response: Option<Response<'_>>,
    ) -> Plan {
        let mut plan = Plan::default();
        let Some(t) = self.journeys.pending.as_ref() else {
            return plan;
        };
        if seq != 0 && seq != t.sequence {
            return plan;
        }
        let operation = t.operation;
        let waiting = t.request != 0 && response.is_none() && error == 0;
        let alive = self
            .operation_info(operation)
            .is_ok_and(|i| i.state == OperationState::Pending as u32);
        if alive && waiting {
            return plan;
        }
        let mut t = self.journeys.pending.take().unwrap();
        let sequence = t.sequence;
        if !alive || error != 0 {
            let _ = self.navigate(t.realm, Command::Abort(sequence));
            if alive {
                let _ = self.finish_operation(operation, error, vec![]);
            }
            plan.cancel = t.request;
            return plan;
        }
        if let Some(response) = response {
            t.address = response.url.into();
            match self.navigate(t.realm, Command::Received(sequence, response)) {
                Ok(p) if p.decision == Decision::Keep => {
                    let _ = self.finish_operation(operation, 0, t.address.into_bytes());
                    return plan;
                }
                Err(e) => {
                    let _ = self.navigate(t.realm, Command::Abort(sequence));
                    let _ = self.finish_operation(operation, e as i32, vec![]);
                    return plan;
                }
                _ => {}
            }
        }
        plan.decision = Decision::Queue;
        plan.sequence = sequence;
        self.journeys.loading.insert(sequence, t);
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text(value: &str) -> Vec<u16> {
        value.encode_utf16().collect()
    }
    #[test]
    fn late_frame_delivery_preserves_replacement_transport() {
        let mut state = State::default();
        state.journeys.frames.insert(7, (22, 42));
        assert_eq!(state.release_frame(7, 21), 0);
        assert_eq!(state.release_frame(7, 22), 42);
        assert_eq!(state.release_frame(7, 22), 0);
    }
    #[test]
    fn retirement_plan_owns_frame_relation_and_transport_cancellation() {
        let mut state = State::default();
        state.navigation.root(1);
        let document = state.dom.document(1, true);
        let frame = state
            .dom
            .parse_document(document, "<iframe src='child'></iframe>")
            .unwrap()[0];
        state.dom.advance_parser(document, 0, false).unwrap();
        state.navigation.attach(&state.dom, 1, frame, 2).unwrap();
        state.journeys.frames.insert(frame, (9, 42));

        assert!(state.retire_failed_frame(frame, 2, 8).unwrap().is_none());
        let plan = state.retire_failed_frame(frame, 2, 9).unwrap().unwrap();
        assert_eq!(plan.decision, Decision::RetireFrame);
        assert_eq!(
            (plan.realm, plan.node, plan.parent, plan.cancel),
            (2, frame, 1, 42)
        );
        assert_eq!(state.navigation.lookup(frame).realm, 2);
        assert_eq!(state.release_frame(frame, 0), 0);
    }
    #[test]
    fn document_preserves_absolute_deadline() {
        let state = State::default();
        assert_eq!(state.document_deadline(17).unwrap(), 17);
        assert!(state.document_deadline(0).unwrap() >= 30_000_000_000);
    }

    fn iframe_state() -> (State, u64, u64) {
        let mut state = State::default();
        state.navigation.root(1);
        let document = state.dom.document(1, true);
        let frames = state
            .dom
            .parse_document(document, "<body><iframe></iframe></body>")
            .unwrap();
        state.dom.advance_parser(document, 0, false).unwrap();
        let frame = frames[0];
        (state, document, frame)
    }

    #[test]
    fn frame_reconciliation_creates_once_and_preserves_attached_realm() {
        let (mut state, _, frame) = iframe_state();
        let first = state.reconcile_frames(1, &[frame]).unwrap();
        assert!(matches!(&first[0], FrameUpdate::Create(_)));
        assert!(matches!(&first[1], FrameUpdate::Publish(1)));
        assert!(matches!(&first[2], FrameUpdate::Start(id) if *id == frame));
        state.navigate(1, Command::Attach(frame, 2)).unwrap();

        let repeated = state.reconcile_frames(1, &[frame]).unwrap();
        assert_eq!(repeated.len(), 1);
        assert!(matches!(&repeated[0], FrameUpdate::Publish(1)));
        assert_eq!(state.navigation.lookup(frame).realm, 2);
    }

    #[test]
    fn detached_frame_reconciliation_retires_relation_and_transport() {
        let (mut state, _document, frame) = iframe_state();
        state.reconcile_frames(1, &[frame]).unwrap();
        state.navigate(1, Command::Attach(frame, 2)).unwrap();
        state.journeys.frames.insert(frame, (8, 41));
        let body = state.dom.node(frame).unwrap().parent;
        state.dom.remove(body, frame).unwrap();

        let updates = state.reconcile_frames(0, &[frame]).unwrap();
        assert!(matches!(&updates[0], FrameUpdate::Retire(plan)
            if (plan.realm, plan.parent, plan.cancel) == (2, 1, 41)));
        assert!(matches!(&updates[1], FrameUpdate::Publish(1)));
        state.navigate(2, Command::Detach).unwrap();
        assert_eq!(state.navigation.lookup(frame).realm, 0);
    }

    #[test]
    fn moving_frame_to_another_parent_retires_old_browsing_context() {
        let mut state = State::default();
        state.navigation.root(1);
        let document = state.dom.document(1, true);
        let first = state.dom.element(document, &text("div")).unwrap();
        let second = state.dom.element(document, &text("div")).unwrap();
        let frame = state.dom.element(document, &text("iframe")).unwrap();
        let body = state.dom.node(document).unwrap().children[0];
        state.dom.append(body, first).unwrap();
        state.dom.append(body, second).unwrap();
        state.dom.append(first, frame).unwrap();
        state.reconcile_frames(1, &[frame]).unwrap();
        state.navigate(1, Command::Attach(frame, 2)).unwrap();
        state.dom.append(second, frame).unwrap();

        let updates = state.reconcile_frames(1, &[frame]).unwrap();
        assert!(matches!(&updates[0], FrameUpdate::Retire(plan) if plan.realm == 2));
        assert!(
            updates
                .iter()
                .any(|update| matches!(update, FrameUpdate::Create(_)))
        );
    }

    #[test]
    fn adopting_frame_into_another_document_retires_old_context() {
        let mut state = State::default();
        state.navigation.root(1);
        state.navigation.root(2);
        let first_document = state.dom.document(1, true);
        let second_document = state.dom.document(2, true);
        let first_body = state.dom.node(first_document).unwrap().children[0];
        let second_body = state.dom.node(second_document).unwrap().children[0];
        let frame = state.dom.element(first_document, &text("iframe")).unwrap();
        state.dom.append(first_body, frame).unwrap();
        state.reconcile_frames(1, &[frame]).unwrap();
        state.navigate(1, Command::Attach(frame, 3)).unwrap();
        state.dom.adopt(second_document, frame).unwrap();
        state.dom.append(second_body, frame).unwrap();

        let updates = state.reconcile_frames(2, &[frame]).unwrap();
        assert!(matches!(&updates[0], FrameUpdate::Retire(plan) if plan.realm == 3));
        assert!(
            updates
                .iter()
                .any(|update| matches!(update, FrameUpdate::Create(_)))
        );
    }
}
