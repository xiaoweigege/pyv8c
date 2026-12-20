//! Untrusted Web IDL input: definitions and exposure only. No runtime routes or build script.
mod archive;
pub mod definition;
pub mod exposure;
pub mod signature;

pub use archive::IdlPackage;
pub use exposure::Exposure;

const MAX_BYTES: usize = 64 * 1024 * 1024;

fn read(path: &std::path::Path) -> anyhow::Result<Vec<u8>> {
    use anyhow::{Context, ensure};
    use std::{fs::File, io::Read};
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .with_context(|| format!("read {}", path.display()))?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "{} exceeds 64 MiB",
        path.display()
    );
    Ok(bytes)
}
