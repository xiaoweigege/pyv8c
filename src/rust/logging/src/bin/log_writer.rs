use std::process::ExitCode;

fn main() -> ExitCode {
    match pyv8c_logging::logging::run_writer_process() {
        Ok(()) => ExitCode::SUCCESS,
        // IPC carries errors. Stderr may be the failed or blocked destination.
        Err(_) => ExitCode::FAILURE,
    }
}
