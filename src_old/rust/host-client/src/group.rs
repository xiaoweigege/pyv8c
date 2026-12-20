//! One top-level page tree. Its native endpoint stays allocated while a
//! submission races shutdown; closing joins the owner, not the submitting thread.
use crate::handle::{PageHandle, PageHost};
use crate::{Operation, error::Result, ffi, reply, string};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct SharedProfileId(u64);
impl SharedProfileId {
    pub(crate) fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct RuntimePageId(u64);
impl RuntimePageId {
    pub(crate) fn get(self) -> u64 {
        self.0
    }
}

pub struct ExecutionGroup {
    pointer: PageHandle,
    pub(crate) profile: SharedProfileId,
    pub(crate) page: RuntimePageId,
}
impl ExecutionGroup {
    pub(super) fn new(pointer: *mut PageHost, profile: u64, page: u64) -> Result<Self> {
        Ok(Self {
            pointer: PageHandle::new(pointer)?,
            profile: SharedProfileId(profile),
            page: RuntimePageId(page),
        })
    }
    pub(crate) fn raw(&self) -> *mut PageHost {
        self.pointer.raw()
    }

    pub fn navigate(&self, url: &str, timeout: u64) -> Result<Arc<Operation>> {
        let url = string(url)?;
        Operation::submit(|out| unsafe {
            ffi::nr_navigation_submit(self.raw(), self.page.get(), url.as_ptr(), timeout, out)
        })
    }
    pub fn replace(&self) -> Result<u64> {
        reply(|out| unsafe { ffi::nr_document_replace(self.raw(), self.page.get(), out) })
            .map(|r| r.0)
    }
    pub fn submit(&self, source: &str, timeout: u64) -> Result<Arc<Operation>> {
        let text = string(source)?;
        Operation::submit(|out| unsafe {
            ffi::nr_evaluate(self.raw(), self.page.get(), text.as_ptr(), timeout, out)
        })
    }
}
impl Drop for ExecutionGroup {
    fn drop(&mut self) {
        unsafe { ffi::nr_page_destroy(self.raw()) };
    }
}
