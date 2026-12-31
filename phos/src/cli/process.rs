use super::{args, commands};
use std::process::ExitCode;

pub fn run() -> ExitCode {
    let start = std::time::Instant::now();
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    let mut timings_index = None;
    if let Some(cmd) = args.first()
        && matches!(cmd.as_str(), "check" | "build" | "test")
        && !(matches!(cmd.as_str(), "check" | "build")
            && args.iter().any(|arg| arg == "--list-targets"))
    {
        let mut tokens = args.iter().enumerate().skip(1);
        while let Some((index, arg)) = tokens.next() {
            if (cmd != "test" && matches!(arg.as_str(), "-p" | "--file" | "--target"))
                || (cmd == "build" && matches!(arg.as_str(), "-o" | "--lto"))
                || (cmd == "test" && args::test::takes_filter_value(arg))
            {
                // A flag cannot occupy an existing option's value position.
                tokens.next();
            } else if arg == "--timings" {
                if timings_index.is_some() {
                    // Duplicate options remain invalid, like other CLI flags.
                    timings_index = None;
                    break;
                }
                timings_index = Some(index);
            }
        }
    }
    let capture = timings_index.map(|index| {
        args.remove(index);
        phos::timings::Capture::start(start)
    });
    let code = match commands::execute(&args) {
        Ok(code) => code,
        Err(e) => {
            eprint!("{}", e.render());
            ExitCode::FAILURE
        }
    };
    if let Some(capture) = capture {
        eprint!("{}", capture.report().render());
    }
    code
}
