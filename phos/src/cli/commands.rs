//! The CLI, --help and the command sections of phos skill share this registry.
use super::args::{
    api, bench, build, cache, check, editor, emit, fmt, init, lint, module, prod, run, skill, test,
    toolchain,
};
#[path = "args/assembly_view.rs"]
mod assembly_view;

use phos::driver::CompileError;
use std::process::ExitCode;

enum Handler {
    Simple(fn(&[String]) -> Result<(), String>),
    Check(fn(&[String]) -> Result<bool, String>),
    Compile(fn(&[String]) -> Result<(), CompileError>),
    Run,
    Bench,
}

pub struct Command {
    pub name: &'static str,
    pub skill: &'static str,
    handler: Handler,
}

macro_rules! command {
    ($name:literal, $kind:ident, $($part:ident)::+) => {
        Command { name: $name, skill: $($part)::+::SKILL, handler: Handler::$kind($($part)::+::run) }
    };
}

pub const COMMANDS: &[Command] = &[
    command!("init", Simple, init),
    command!("build", Compile, build),
    command!("check", Compile, check),
    Command {
        name: "run",
        skill: run::SKILL,
        handler: Handler::Run,
    },
    command!("test", Check, test),
    command!("fmt", Check, fmt),
    command!("lint", Simple, lint),
    command!("prod", Compile, prod),
    command!("asm", Compile, assembly_view),
    command!("emit", Compile, emit),
    Command {
        name: "bench",
        skill: bench::SKILL,
        handler: Handler::Bench,
    },
    command!("editor vscode", Simple, editor::vscode),
    command!("mod get", Simple, module::get),
    command!("mod update", Simple, module::update),
    command!("mod list", Simple, module::list),
    command!("mod graph", Compile, module::graph),
    command!("mod install", Compile, module::install),
    command!("mod vendor", Simple, module::vendor),
    command!("cache info", Simple, cache::info),
    command!("cache clean", Simple, cache::clean),
    command!("toolchain version", Simple, toolchain),
    command!("skill", Simple, skill),
];

fn usage(group: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if group.is_empty() {
        out.push_str("Phos · phos --version\n\n");
    }
    for command in COMMANDS.iter().filter(|c| c.name.starts_with(group)) {
        let line = command.skill.lines().next().unwrap_or_default();
        let _ = writeln!(out, "  {}", line.trim_start_matches("Verwendung: "));
    }
    if group.is_empty() {
        let _ = writeln!(out, "\n{}", api::skill(&[]).unwrap_or_default());
    }
    out
}

fn result(name: &str, value: Result<bool, String>, error_code: u8) -> ExitCode {
    match value {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("phos {name}: {e}");
            ExitCode::from(error_code)
        }
    }
}

pub fn execute(input: &[String]) -> Result<ExitCode, CompileError> {
    let Some((head, rest)) = input.split_first() else {
        return Err(CompileError::Frontend(usage("")));
    };
    let (name, args) = match head.as_str() {
        "--version" | "-V" if rest.is_empty() => {
            println!("phos {}", phos::version::display());
            return Ok(ExitCode::SUCCESS);
        }
        "--help" | "-h" if rest.is_empty() => {
            print!("{}", usage(""));
            return Ok(ExitCode::SUCCESS);
        }
        "api" => {
            let code = if rest.first().is_some_and(|s| s == "diff") {
                2
            } else {
                1
            };
            return Ok(result("api", api::run(rest), code));
        }
        "mod" | "cache" | "editor" | "toolchain" => match rest.split_first() {
            None => return Err(CompileError::Frontend(usage(head))),
            Some((op, [])) if matches!(op.as_str(), "-h" | "--help") => {
                print!("{}", usage(head));
                return Ok(ExitCode::SUCCESS);
            }
            Some((op, args)) => (format!("{head} {op}"), args),
        },
        _ => (head.clone(), rest),
    };
    let command = COMMANDS.iter().find(|c| c.name == name).ok_or_else(|| {
        CompileError::Frontend(format!("Unbekannter Befehl: phos {name}\n{}", usage("")))
    })?;
    if args == ["--help"] || args == ["-h"] {
        println!("{}", command.skill);
        return Ok(ExitCode::SUCCESS);
    }
    match command.handler {
        Handler::Simple(run) => {
            run(args).map_err(|e| CompileError::Frontend(format!("phos {name}: {e}\n")))?
        }
        Handler::Check(run) => {
            return Ok(result(&name, run(args), if name == "fmt" { 2 } else { 1 }));
        }
        Handler::Compile(run) => run(args)?,
        Handler::Bench | Handler::Run => {
            let (args, forward) = match args.iter().position(|a| a == "--") {
                Some(i) => (&args[..i], &args[i + 1..]),
                None => (args, &[][..]),
            };
            if matches!(command.handler, Handler::Run) {
                return run::run(args, forward);
            }
            bench::run(args, forward)?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn group_skill(group: &str) -> String {
    usage(group)
}
