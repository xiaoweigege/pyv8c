use pyv8c_idl::{Exposure, IdlPackage};

fn measure(path: &std::ffi::OsStr) -> anyhow::Result<()> {
    use pyv8c_idl::ResolvedPlan;
    use std::{fs, time::Instant};
    let zip = fs::read(path)?;

    // Drop the last lease between rounds. File reads and process startup are excluded.
    for _ in 0..5 {
        let start = Instant::now();
        let package = IdlPackage::from_bytes(&zip)?;
        let decode = start.elapsed();
        drop(package);
        let start = Instant::now();
        let plan = ResolvedPlan::from_bytes(&zip)?;
        let cold = start.elapsed();
        let start = Instant::now();
        let shared = ResolvedPlan::from_bytes(&zip)?;
        let hit = start.elapsed();
        anyhow::ensure!(std::sync::Arc::ptr_eq(&plan, &shared));
        println!(
            "decode/cold/shared us: {} {} {}",
            decode.as_micros(),
            cold.as_micros(),
            hit.as_micros()
        );
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let path = std::env::args_os().nth(1).expect("provide a ZIP path");
    if let Some(environment) = std::env::args_os().nth(2) {
        if environment == "--compact" {
            let raw = serde_json::from_reader(std::io::stdin().lock())?;
            let data = Exposure::compact_capture(&IdlPackage::load(path)?, raw)?;
            serde_json::to_writer(std::io::stdout().lock(), &data)?;
            return Ok(());
        }
        if environment == "--expand" {
            let package = IdlPackage::load(&path)?;
            let env = package.exposure()?;
            serde_json::to_writer(std::io::stdout().lock(), &env.observations(&package)?)?;
            return Ok(());
        }
        if environment == "--measure" {
            return measure(&path);
        }
        let plan = pyv8c_idl::BrowserConfig::load(path.as_ref(), environment.as_ref())?.plan;
        anyhow::ensure!(
            std::path::Path::new(&path).file_stem()
                == Some(std::ffi::OsStr::new(plan.chromium_version())),
            "mislabeled archive"
        );
        println!(
            "Chromium {}: {} interfaces, {} members",
            plan.chromium_version(),
            plan.interface_count(),
            plan.member_count()
        );
        return Ok(());
    }
    let plan = IdlPackage::load(path)?;
    println!(
        "Chromium {}: {} interfaces, {} other definitions",
        plan.chromium_version(),
        plan.interface_count(),
        plan.definition_count()
    );
    Ok(())
}
