use crate::ExecutionGroup;
use crate::{
    error::{Result, check},
    ffi,
    protocol::{HOST_ABI_VERSION, Status},
    reply, string,
};
use std::{collections::BTreeMap, ffi::CString};
use std::{ffi::c_void, sync::Arc};

pub fn initialize(directory: &str) -> Result<()> {
    let path = string(directory)?;
    unsafe {
        if ffi::nr_host_abi_version() != HOST_ABI_VERSION {
            return check(Status::InvalidArgument as i32);
        }
        check(ffi::nr_initialize(path.as_ptr()))
    }
}
pub fn shutdown() -> Result<()> {
    unsafe { check(ffi::nr_shutdown()) }
}

pub struct Host {
    pointer: crate::handle::BrowserHandle,
    config: crate::BrowserConfig,
}
impl Host {
    pub fn create(config: crate::BrowserConfig) -> Result<Arc<Self>> {
        let mut pointer = std::ptr::null_mut();
        unsafe {
            check(ffi::nr_browser_create(config.raw(), &mut pointer))?;
        }
        Ok(Arc::new(Self {
            pointer: crate::handle::BrowserHandle::new(pointer)?,
            config,
        }))
    }
    pub fn idl_version(&self) -> &str {
        &self.config.version
    }
    pub fn environment(&self) -> &crate::Environment {
        &self.config.environment
    }
    fn raw(&self) -> *mut crate::handle::BrowserHost {
        self.pointer.raw()
    }
    pub fn close(&self) -> Result<()> {
        check(unsafe { ffi::nr_browser_close(self.raw()) })
    }
    pub fn profile(&self, overrides: Option<&str>) -> Result<(u64, Arc<crate::Environment>)> {
        let settings = self.config.profile(overrides)?;
        let ua = &settings.user_agent;
        let languages = &settings.accept_language;
        let id = reply(|out| unsafe {
            ffi::nr_profile_create(self.raw(), ua.as_ptr(), languages.as_ptr(), out)
        })
        .map(|result| result.0)?;
        Ok((id, settings))
    }
    pub fn extension_id(&self, action: &str, name: &str) -> Result<u32> {
        self.config.extension_id(action, name)
    }
    pub fn fixed_extensions(&self, payload: &str) -> Result<BTreeMap<u32, CString>> {
        self.config.fixed_extensions(payload)
    }
    pub fn profile_diagnostics(&self, profile: u64, reset: bool) -> Result<String> {
        reply(|out| unsafe { ffi::nr_profile_diagnostics(self.raw(), profile, reset, out) })
            .map(|result| result.1)
    }

    /// # Safety
    /// dispatch must accept a pointer to T and obey the Host extension ABI.
    /// The session must retain callback data until the group is closed.
    pub unsafe fn page<T>(
        &self,
        profile: u64,
        entries: &[PageEntry<T>],
        dispatch: ffi::Extension,
    ) -> Result<Arc<ExecutionGroup>> {
        let views: Vec<_> = entries.iter().map(|entry| entry.view(dispatch)).collect();
        let mut endpoint = std::ptr::null_mut();
        let (page, _) = reply(|out| unsafe {
            ffi::nr_page_create(
                self.raw(),
                profile,
                views.as_ptr(),
                views.len(),
                &mut endpoint,
                out,
            )
        })?;
        let group = Arc::new(ExecutionGroup::new(endpoint, profile, page)?);
        Ok(group)
    }
    pub fn close_page(&self, group: &Arc<ExecutionGroup>) -> Result<()> {
        check(unsafe { ffi::nr_page_close(self.raw(), group.profile.get(), group.raw()) })
    }
    pub fn close_profile(&self, profile: u64) -> Result<()> {
        check(unsafe { ffi::nr_profile_close(self.raw(), profile) })
    }
}
pub struct PageEntry<T> {
    pub id: u32,
    pub json: Option<CString>,
    pub frame_json: Option<CString>,
    pub callback: Option<Arc<T>>,
}
impl<T> PageEntry<T> {
    fn view(&self, dispatch: ffi::Extension) -> ffi::ExtensionEntry {
        let callback = self.callback.as_ref();
        ffi::ExtensionEntry {
            json: self.json.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            frame_json: self
                .frame_json
                .as_ref()
                .map_or(std::ptr::null(), |s| s.as_ptr()),
            callback: callback.map(|_| dispatch),
            data: callback.map_or(std::ptr::null_mut(), |entry| {
                Arc::as_ptr(entry) as *mut c_void
            }),
            id: self.id,
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            eprintln!("Host release failed: {error:?}");
        }
        unsafe { ffi::nr_browser_destroy(self.raw()) }
    }
}
