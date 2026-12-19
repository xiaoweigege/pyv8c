//! Independent of the Python interpreter, V8 and Browser session state.
include!(concat!(env!("OUT_DIR"), "/host.rs"));
#[path = "../registry/result.rs"]
mod result;
pub use result::WebType;
mod value;
pub use value::WebResult;
include!(concat!(env!("OUT_DIR"), "/web_api.rs"));
mod archive;
mod definition;
mod environment;
mod exposure;
mod extensions;
pub use archive::IdlPackage;
pub use environment::Environment;
pub use exposure::Exposure;
mod cache;
mod config;
mod linker;
mod plan;
mod view;
use anyhow::{Context, Result, ensure};
pub use config::BrowserConfig;
pub use plan::ResolvedPlan;
use std::{fs::File, io::Read, path::Path};
use view::{Global, Interface, Member};
pub use view::{Receiver, WindowPlan};
const MAX_BYTES: usize = 64 * 1024 * 1024;
fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .with_context(|| format!("read {}", path.display()))?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "{} exceeds 64 MiB",
        path.display()
    );
    Ok(bytes)
}
#[cfg(test)]
mod tests;
