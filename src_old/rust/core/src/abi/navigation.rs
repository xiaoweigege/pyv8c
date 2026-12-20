//! A returned plan owns its byte views until the host releases it. Nothing
//! points into the mutable tree while V8 installs or detaches a context.
use super::{agents::AgentOrigin, host_actions::View, output};
use crate::{
    Runtime,
    error::ErrorCode,
    navigation::{Decision, Plan, Response},
};
#[repr(C)]
pub struct Header {
    name: View,
    value: View,
}
#[repr(C)]
pub struct Input {
    op: u32,
    status: u32,
    realm: u64,
    node: u64,
    sequence: u64,
    deadline: u64,
    text: View,
    body: View,
    headers: *const Header,
    count: usize,
    request: u64,
    error: i32,
}
#[repr(C)]
#[derive(Default)]
pub struct Reply {
    kind: u32,
    same_origin: u32,
    realm: u64,
    node: u64,
    parent: u64,
    top: u64,
    sequence: u64,
    deadline: u64,
    url: View,
    base: View,
    origin: AgentOrigin,
    children: *const u64,
    count: usize,
    owner: *mut Plan,
    cancel: u64,
}
const _: () = assert!(
    std::mem::size_of::<Header>() == 32
        && std::mem::align_of::<Header>() == 8
        && std::mem::size_of::<Input>() == 104
        && std::mem::align_of::<Input>() == 8
        && std::mem::size_of::<Reply>() == 176
        && std::mem::align_of::<Reply>() == 8
        && std::mem::offset_of!(Input, text) == 40
        && std::mem::offset_of!(Input, headers) == 72
        && std::mem::offset_of!(Reply, origin) == 88
        && std::mem::offset_of!(Reply, children) == 144
        && std::mem::offset_of!(Reply, owner) == 160
);
impl Reply {
    fn from_plan(plan: Plan, same: bool) -> Self {
        let mut out = Self::borrowed(&plan, same);
        if out.count != 0
            || matches!(
                plan.decision,
                Decision::Fetch(..) | Decision::Commit(_) | Decision::Create(_)
            )
        {
            out.owner = Box::into_raw(Box::new(plan));
        }
        out
    }
    pub(super) fn borrowed(plan: &Plan, same: bool) -> Self {
        let mut out = Self {
            cancel: plan.cancel,
            realm: plan.realm,
            node: plan.node,
            parent: plan.parent,
            top: plan.top,
            sequence: plan.sequence,
            deadline: plan.deadline,
            same_origin: same.into(),
            ..Default::default()
        };
        out.kind = match &plan.decision {
            Decision::Ignore => 0,
            Decision::Create(origin) => {
                out.origin = AgentOrigin::borrowed(origin);
                1
            }
            Decision::Load => 7,
            Decision::Fetch(url, base) => {
                out.url = View::new(url.as_bytes());
                out.base = View::new(base.as_bytes());
                2
            }
            Decision::Queue => 3,
            Decision::Commit(origin) => {
                out.origin = AgentOrigin::borrowed(origin);
                4
            }
            Decision::Notify => 5,
            Decision::Keep => 6,
            Decision::RetireFrame => 8,
        };
        if !plan.children.is_empty() {
            out.children = plan.children.as_ptr();
            out.count = plan.children.len();
        }
        out
    }
}
unsafe fn text(view: &View) -> Result<&str, ErrorCode> {
    std::str::from_utf8(unsafe { view.bytes()? }).map_err(|_| ErrorCode::InvalidArgument)
}
/// # Safety
/// Input spans are borrowed until return. Release output exactly once on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_navigation(
    rt: *mut Runtime,
    input: *const Input,
    out: *mut Reply,
) -> i32 {
    unsafe {
        output(rt, out, false, |s| {
            let i = input.as_ref().ok_or(ErrorCode::InvalidArgument)?;
            use crate::navigation::Command::*;
            let mut headers = Vec::new();
            let command = match i.op {
                4 => Lookup(i.node),
                16 => {
                    return Ok(Reply::from_plan(
                        s.bind_transport(i.node, i.sequence, i.request),
                        false,
                    ));
                }
                9 => {
                    if i.count != 0 {
                        if i.headers.is_null()
                            || i.count > isize::MAX as usize / std::mem::size_of::<Header>()
                        {
                            return Err(ErrorCode::InvalidArgument);
                        }
                        for header in std::slice::from_raw_parts(i.headers, i.count) {
                            headers.push((
                                text(&header.name)?,
                                text(&header.value).unwrap_or_default(),
                            ));
                        }
                    }

                    let response = Response {
                        status: i.status,
                        url: text(&i.text)?,
                        body: i.body.bytes()?,
                        headers: &headers,
                    };
                    let plan =
                        s.receive_navigation(i.realm, i.node, i.sequence, i.error, response)?;
                    let same = s.agents.same_origin(plan.parent, plan.realm);
                    return Ok(Reply::from_plan(plan, same));
                }

                14 => ChildRealms,
                _ => return Err(ErrorCode::InvalidArgument),
            };
            let plan = s.navigate(i.realm, command)?;
            let same = s.agents.same_origin(plan.parent, plan.realm);
            Ok(Reply::from_plan(plan, same))
        })
    }
}
/// # Safety
/// The pointer must be null or the unreleased owner of a navigation reply.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_navigation_free(owner: *mut Plan) {
    if !owner.is_null() {
        drop(unsafe { Box::from_raw(owner) });
    }
}
