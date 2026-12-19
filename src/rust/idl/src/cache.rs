use crate::{IdlPackage, MAX_BYTES, ResolvedPlan, linker};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, Weak},
};
// Capability table and view version are constants of this linked crate. No cache
// survives a module change. Weak entries do not extend the last consumer's lease.
type Cache = HashMap<[u8; 32], Weak<ResolvedPlan>>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
// Serialize cold loads of the same digest without holding the cache lock while decoding.
static LOADS: [Mutex<()>; 32] = [const { Mutex::new(()) }; 32];
pub(super) fn load(bytes: &[u8]) -> Result<Arc<ResolvedPlan>> {
    ensure!(bytes.len() <= MAX_BYTES, "IDL input exceeds 64 MiB");
    let key: [u8; 32] = Sha256::digest(bytes).into();
    let lookup = || {
        CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .and_then(Weak::upgrade)
    };
    if let Some(plan) = lookup() {
        return Ok(plan);
    }
    let _load = LOADS[key[0] as usize % LOADS.len()]
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(plan) = lookup() {
        return Ok(plan);
    }
    let package = IdlPackage::from_bytes(bytes)?;
    let plan = Arc::new(linker::build(&package, &package.exposure()?)?);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, entry| entry.strong_count() > 0);
    cache.insert(key, Arc::downgrade(&plan));
    Ok(plan)
}
