//! Shared target, build profile and native toolchain options.
use phos::comptime::{BuildContext, NativeLto};
use phos::driver::CompileError;
use phos::manifest::{discover_manifest, valid_name};
use std::path::Path;

pub(super) fn file_arg(value: Option<&str>) -> Result<&Path, CompileError> {
    let path = value
        .filter(|name| !name.is_empty() && !name.starts_with('-'))
        .map(Path::new)
        .ok_or_else(|| {
            CompileError::Frontend("--file benötigt einen lokalen Dateipfad.\n".into())
        })?;
    if !path.is_file() {
        return Err(CompileError::Frontend(format!(
            "--file: Keine reguläre Datei unter `{}`.\n",
            path.display()
        )));
    }
    Ok(path)
}

pub struct Target<'a> {
    pub file: bool,
    pub path: &'a Path,
    pub profile: Option<&'a str>,
    pub lto: Option<NativeLto>,
    pub size_optimization: Option<phos::comptime::SizeOptimization>,
    pub output: Option<&'a Path>,
    pub reverse: bool,
    pub depth: Option<usize>,
    pub json: bool,
}

impl<'a> Target<'a> {
    pub fn parse(cmd: &str, args: &'a [String]) -> Result<Self, CompileError> {
        let command = match cmd {
            "graph" => "mod graph",
            "install" => "mod install",
            _ => cmd,
        };
        let usage = || {
            CompileError::Frontend(format!(
                "Ungültige Argumente. Hilfe mit phos {command} --help.\n"
            ))
        };
        let mut args = args.iter().map(String::as_str);
        let mut target = None;
        let mut file = false;
        let mut profile = None;
        let mut lto = None;
        let mut size_optimization = None;
        let mut output = None;
        let mut reverse = false;
        let mut json = false;
        let mut depth = None;
        while let Some(arg) = args.next() {
            match arg {
                "--file"
                    if target.is_none() && matches!(cmd, "run" | "build" | "check" | "emit") =>
                {
                    target = Some(file_arg(args.next())?);
                    file = true;
                }
                "--reverse" if cmd == "graph" && !reverse => reverse = true,
                "--json" if cmd == "graph" && !json => json = true,
                "--depth" if cmd == "graph" && depth.is_none() => {
                    depth = Some(
                        args.next()
                            .and_then(|n| n.parse::<usize>().ok())
                            .ok_or_else(usage)?,
                    );
                }
                "-p" if profile.is_none() => {
                    profile = Some(args.next().filter(|s| valid_name(s)).ok_or_else(usage)?)
                }
                "--opt" if matches!(cmd, "build" | "run") && size_optimization.is_none() => {
                    size_optimization = Some(parse_size_optimization(args.next().unwrap_or(""))?);
                }
                s if matches!(cmd, "build" | "run")
                    && size_optimization.is_none()
                    && s.starts_with("--opt=") =>
                {
                    size_optimization =
                        Some(parse_size_optimization(s.strip_prefix("--opt=").unwrap())?);
                }
                "--lto" if matches!(cmd, "build" | "run") && lto.is_none() => {
                    lto = Some(parse_lto(args.next().unwrap_or(""))?);
                }
                s if matches!(cmd, "build" | "run") && lto.is_none() && s.starts_with("--lto=") => {
                    lto = Some(parse_lto(s.strip_prefix("--lto=").unwrap())?);
                }
                "-o" if cmd == "build" && output.is_none() => {
                    output = Some(Path::new(
                        args.next()
                            .filter(|s| !s.is_empty() && !s.starts_with('-'))
                            .ok_or_else(usage)?,
                    ))
                }
                s if !s.starts_with('-') && !s.is_empty() && target.is_none() => {
                    target = Some(Path::new(s))
                }
                _ => {
                    return Err(CompileError::Frontend(format!(
                        "Fehler: Unerwartetes Argument `{arg}` bei phos {command}.\nphos {command} --help\n"
                    )));
                }
            }
        }
        let target = match (target, cmd) {
            (Some(t), _) => t,
            (None, "build" | "graph") if Path::new("main.phos").is_file() => Path::new("main.phos"),
            (None, "graph") => Path::new("__init__.phos"),
            (None, "build" | "check") => Path::new("."),
            _ => return Err(usage()),
        };
        if lto.is_some() && profile.is_some_and(|p| p != "prod") {
            return Err(lto_profile_error());
        }
        Ok(Self {
            path: target,
            file,
            profile,
            lto,
            size_optimization,
            output,
            reverse,
            json,
            depth,
        })
    }

    pub fn context(&self, cmd: &str) -> Result<BuildContext, CompileError> {
        let target = self.path;
        let profile = self.profile;
        let lto = self.lto;
        let source = if matches!(cmd, "run" | "build" | "graph") && !phos::source::is_source(target)
        {
            Path::new(".")
        } else {
            target
        };
        let explicit_script = self.file
            || matches!(cmd, "check" | "run" | "build")
                && phos::source::is_source(target)
                && target.is_file();
        let manifest = if explicit_script {
            phos::manifest::discover_file_manifest(target).map_err(CompileError::Frontend)?
        } else {
            Some(discover_manifest(source).map_err(CompileError::Frontend)?)
        };
        let mut ctx = BuildContext::for_host(
            profile
                .or(manifest.as_ref().and_then(|m| m.default_profile.as_deref()))
                .unwrap_or("dev"),
        );
        if lto.is_some() && ctx.profile != "prod" {
            return Err(lto_profile_error());
        }
        ctx.lto = lto;
        ctx.size_optimization = self.size_optimization;
        Ok(ctx)
    }
}

fn parse_lto(value: &str) -> Result<NativeLto, CompileError> {
    NativeLto::parse(value).ok_or_else(|| {
        CompileError::Frontend(format!(
            "Ungültiger --lto-Modus `{value}`: erwartet off oder thin.\n"
        ))
    })
}

fn lto_profile_error() -> CompileError {
    CompileError::Frontend("--lto ist nur im Profil prod für Programme verfügbar.\n".into())
}

fn parse_size_optimization(value: &str) -> Result<phos::comptime::SizeOptimization, CompileError> {
    phos::comptime::SizeOptimization::parse(value).ok_or_else(|| {
        CompileError::Frontend(format!(
            "Ungültiger --opt-Modus `{value}`: erwartet s oder z.\n"
        ))
    })
}
