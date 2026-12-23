use std::process::ExitCode;

fn main() -> ExitCode {
    match pyv8c_logging::logging::run_writer_process() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pyv8c-log-writer: {error}");
            ExitCode::FAILURE
        }
    }
}
