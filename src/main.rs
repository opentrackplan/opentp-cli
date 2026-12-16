use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(opentp::cli::run(std::env::args().skip(1).collect()))
}
