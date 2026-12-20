//! Offline definition and exposure tool. Never links an implementation crate.
use anyhow::{Context, Result, bail, ensure};
use pyv8c_idl::{Exposure, IdlPackage};
use std::io::{stdin, stdout};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .context("inspect <archive.zip> [--compact | --expand]")?;
    let mode = args.next();
    ensure!(args.next().is_none(), "unexpected arguments");
    let package = IdlPackage::load(path)?;
    let output = match mode {
        None => {
            println!(
                "Chromium {}: {} interfaces, {} auxiliary definitions",
                package.chromium_version(),
                package.interface_count(),
                package.definition_count()
            );
            return Ok(());
        }
        Some(mode) if mode == "--compact" => {
            Exposure::compact_capture(&package, serde_json::from_reader(stdin().lock())?)?
        }
        Some(mode) if mode == "--expand" => package.exposure()?.observations(&package)?,
        Some(mode) => bail!("unknown inspect mode: {mode:?}"),
    };
    serde_json::to_writer(stdout().lock(), &output)?;
    Ok(())
}
