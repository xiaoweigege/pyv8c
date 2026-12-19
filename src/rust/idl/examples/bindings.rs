//! Export the exact build-script outputs without guessing Cargo OUT_DIR paths.
use std::{fs, path::PathBuf};
fn main() -> anyhow::Result<()> {
    if let Some(path) = std::env::args_os().nth(1).map(PathBuf::from) {
        let header = include_bytes!(concat!(env!("OUT_DIR"), "/binding_abi.h"));
        if fs::read(&path).ok().as_deref() != Some(header) {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, header)?;
        }
    } else {
        println!(
            "{}",
            include_str!(concat!(env!("OUT_DIR"), "/registry.json"))
        );
    }
    Ok(())
}
