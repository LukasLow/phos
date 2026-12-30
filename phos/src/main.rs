#[path = "cli/_rust.rs"]
mod cli;

fn main() -> std::process::ExitCode {
    cli::run()
}
