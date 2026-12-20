//! Browser-local immutable IDL input. Native linking and cached plans remain
//! in the single engine DLL used by every page.
use crate::engine::{self, Sink};
use std::{ffi::c_void, sync::Arc};
pub struct Idl {
    version: String,
    bytes: Arc<[u8]>,
    members: String,
}
unsafe impl Send for Idl {}
unsafe impl Sync for Idl {}
unsafe extern "C" fn collect(data: *mut c_void, p: *const u8, len: usize) {
    if len == 0 {
        return;
    }
    let out = unsafe { &mut *data.cast::<String>() };
    let value = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p, len) });
    out.push_str(&value);
}
impl Idl {
    pub fn load(bytes: Arc<[u8]>) -> Result<Self, String> {
        let mut version = String::new();
        let status = unsafe {
            engine::nr_engine_validate_idl(
                bytes.as_ptr(),
                bytes.len(),
                collect as Sink,
                std::ptr::from_mut(&mut version).cast(),
            )
        };
        if status != 0 {
            return Err(if version.is_empty() {
                "Invalid IDL archive".into()
            } else {
                version
            });
        }
        let mut catalog = String::new();
        let status = unsafe {
            engine::nr_engine_catalog_idl(
                bytes.as_ptr(),
                bytes.len(),
                collect as Sink,
                std::ptr::from_mut(&mut catalog).cast(),
            )
        };
        if status != 0 {
            return Err(if catalog.is_empty() {
                "Invalid IDL archive".into()
            } else {
                catalog
            });
        }
        Ok(Self {
            version,
            bytes,
            members: catalog,
        })
    }
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn bytes(&self) -> Arc<[u8]> {
        self.bytes.clone()
    }
    pub fn members(&self) -> &str {
        &self.members
    }
    pub fn validate(
        &self,
        interface: &str,
        key: &str,
        kind: &str,
        fixed: Option<&str>,
    ) -> Result<(), String> {
        let (version, rows): (String, Vec<(u32, String, String, String)>) =
            serde_json::from_str(&self.members).map_err(|e| e.to_string())?;
        if version != self.version {
            return Err("Invalid linked IDL version".into());
        }
        let matching = rows
            .iter()
            .filter(|(_, i, k, a)| i == interface && k == key && a == kind)
            .count();
        if matching == 0 {
            return Err(format!("unknown or protected {kind}: {interface}.{key}"));
        }
        if matching > 1 {
            return Err(format!("ambiguous {kind}: {interface}.{key}"));
        }
        if let Some(value) = fixed {
            let parsed: serde_json::Value =
                serde_json::from_str(value).map_err(|e| e.to_string())?;
            if parsed.is_object()
                || parsed.is_array() && !(interface == "Navigator" && key == "languages")
            {
                return Err("Expected a scalar override".into());
            }
        }
        Ok(())
    }
}
