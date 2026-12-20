//! The SDK owns linking and validation. Copy only public snapshots and override inputs.
use crate::{
    error::{Error, Result},
    ffi, reply, string,
};
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
    ptr,
    sync::Arc,
};

#[derive(Default)]
pub struct Environment {
    json: String,
    pub(crate) user_agent: CString,
    pub(crate) accept_language: CString,
    values: Vec<(u32, CString, Option<CString>)>,
}
impl Environment {
    pub fn json(&self) -> &str {
        &self.json
    }
    pub fn extension_values(&self) -> &[(u32, CString, Option<CString>)] {
        &self.values
    }
    unsafe extern "C" fn collect(
        data: *mut c_void,
        id: u32,
        value: *const c_char,
        frame: *const c_char,
    ) {
        let env = unsafe { &mut *data.cast::<Self>() };
        let value = unsafe { CStr::from_ptr(value) }.to_owned();
        let frame = (!frame.is_null()).then(|| unsafe { CStr::from_ptr(frame) }.to_owned());
        if id == u32::MAX {
            env.user_agent = value;
            env.accept_language = frame.unwrap_or_default();
        } else {
            env.values.push((id, value, frame))
        }
    }
}
struct Lease(ptr::NonNull<c_void>);
// SAFETY: the SDK config and plan are immutable, and their last release is thread independent.
unsafe impl Send for Lease {}
unsafe impl Sync for Lease {}
impl Drop for Lease {
    fn drop(&mut self) {
        unsafe { ffi::nr_config_destroy(self.0.as_ptr()) }
    }
}
impl Lease {
    fn snapshot(&self, patch: *const c_char) -> Result<Arc<Environment>> {
        let mut env = Environment::default();
        env.json = reply(|out| unsafe {
            ffi::nr_config_environment(
                self.0.as_ptr(),
                patch,
                ptr::from_mut(&mut env).cast(),
                Environment::collect,
                out,
            )
        })?
        .1;
        Ok(Arc::new(env))
    }
}
pub struct BrowserConfig {
    lease: Lease,
    pub(crate) version: String,
    pub(crate) environment: Arc<Environment>,
}
impl BrowserConfig {
    pub(crate) fn raw(&self) -> *const c_void {
        self.lease.0.as_ptr()
    }
    pub fn read_environment(path: &Path) -> std::io::Result<String> {
        use std::io::Read;
        let mut data = String::new();
        std::fs::File::open(path)?
            .take(67108865)
            .read_to_string(&mut data)?;
        if data.len() > 67108864 {
            return Err(std::io::Error::other("environment exceeds 64 MiB"));
        }
        Ok(data)
    }
    pub fn from_input(path: &Path, defaults: &Path, patch: Option<&str>) -> Result<Self> {
        let path = string(&path.to_string_lossy())?;
        let defaults = string(&defaults.to_string_lossy())?;
        let patch = patch.map(string).transpose()?;
        let mut config = ptr::null_mut();
        let (_, version) = reply(|out| unsafe {
            ffi::nr_config_load(
                path.as_ptr(),
                defaults.as_ptr(),
                patch.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
                &mut config,
                out,
            )
        })?;
        let lease = Lease(
            ptr::NonNull::new(config).ok_or_else(|| Error::invalid_argument("missing plan"))?,
        );
        let environment = lease.snapshot(ptr::null())?;
        Ok(Self {
            lease,
            version,
            environment,
        })
    }
    pub(crate) fn profile(&self, input: Option<&str>) -> Result<Arc<Environment>> {
        match input {
            None => Ok(self.environment.clone()),
            Some(patch) => self.lease.snapshot(string(patch)?.as_ptr()),
        }
    }
    pub(crate) fn extension_id(&self, action: &str, name: &str) -> Result<u32> {
        let action = string(action)?;
        let name = string(name)?;
        let (id, _) = reply(|out| unsafe {
            ffi::nr_config_member(self.raw(), action.as_ptr(), name.as_ptr(), out)
        })?;
        u32::try_from(id).map_err(Error::invalid_argument)
    }
    pub(crate) fn fixed_extensions(&self, payload: &str) -> Result<BTreeMap<u32, CString>> {
        let payload = string(payload)?;
        let mut values = BTreeMap::new();
        unsafe extern "C" fn collect(
            data: *mut c_void,
            id: u32,
            value: *const c_char,
            _: *const c_char,
        ) {
            let values = unsafe { &mut *data.cast::<BTreeMap<u32, CString>>() };
            values.insert(id, unsafe { CStr::from_ptr(value) }.to_owned());
        }
        reply(|out| unsafe {
            ffi::nr_config_fixed(
                self.raw(),
                payload.as_ptr(),
                ptr::from_mut(&mut values).cast(),
                collect,
                out,
            )
        })?;
        Ok(values)
    }
}
