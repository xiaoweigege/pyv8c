use anyhow::{Context, Result, ensure};
use pyv8c_idl::IdlPackage;
use pyv8c_web::environment::Environment;
use std::{env, fs, io};

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let path = args
        .next()
        .context("coverage <runtime.zip> [environment.json]")?;
    let package = IdlPackage::load(path)?;
    if let Some(env) = args.next() {
        let _: Environment = serde_json::from_slice(&fs::read(env)?)?;
    }
    ensure!(args.next().is_none(), "unexpected arguments");
    let result = pyv8c_bindings::coverage(&package)?;
    serde_json::to_writer(io::stdout().lock(), &result)?;
    Ok(())
}
