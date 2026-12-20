use crate::{
    cache, read,
    view::{Global, Interface, Member},
};
use anyhow::Result;
use std::{path::Path, sync::Arc};
#[derive(Debug)]
pub struct ResolvedPlan {
    pub(crate) chromium: String,
    pub(crate) strings: Vec<u8>,
    pub(crate) interfaces: Vec<Interface>,
    pub(crate) by_name: Vec<u16>,
    pub(crate) members: Vec<Member>,
    pub(crate) setting_ids: Vec<(usize, u32)>,
    pub(crate) globals: Vec<Global>,
    pub(crate) objects: Vec<u16>,
    pub(crate) template_rows: Vec<u16>,
    pub(crate) anchors: crate::linker::Anchors,
}
impl ResolvedPlan {
    pub fn load(path: impl AsRef<Path>) -> Result<Arc<Self>> {
        Self::from_bytes(&read(path.as_ref())?)
    }
    pub fn from_bytes(bytes: &[u8]) -> Result<Arc<Self>> {
        cache::load(bytes)
    }
    pub fn chromium_version(&self) -> &str {
        &self.chromium
    }
    pub fn interface_count(&self) -> usize {
        self.interfaces.len()
    }
    pub fn member_count(&self) -> usize {
        self.members.len()
    }
}
