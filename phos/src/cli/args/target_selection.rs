//! CLI target selection for the native backend. A different target is
//! diagnosed before project discovery, compilation or output publication.
use std::{fs, path::PathBuf, process::Command};

pub(super) const COMPILED_TARGET: &str = env!("PHOS_COMPILED_TARGET");

const TARGETS: [&str; 10] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "wasm32-wasip1",
    "wasm32-unknown-unknown",
];

#[derive(Default)]
pub(super) struct Selection<'a> {
    os: Option<&'static str>,
    arch: Option<&'static str>,
    musl: bool,
    triple: Option<&'a str>,
}

impl<'a> Selection<'a> {
    pub(super) fn take(
        &mut self,
        arg: &'a str,
        args: &mut impl Iterator<Item = &'a str>,
    ) -> Result<bool, String> {
        fn set<T>(slot: &mut Option<T>, value: T, arg: &str) -> Result<(), String> {
            if slot.is_some() {
                return Err(format!(
                    "Wiederholte oder widersprüchliche Zielauswahl `{arg}`."
                ));
            }
            *slot = Some(value);
            Ok(())
        }
        match arg {
            "--target" => {
                let value = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .ok_or("--target benötigt ein Zieltriple.")?;
                if !TARGETS.contains(&value) {
                    return Err(format!("Unbekanntes Ziel `{value}`; siehe --list-targets."));
                }
                set(&mut self.triple, value, arg)?;
            }
            "--linux" => set(&mut self.os, "linux", arg)?,
            "--darwin" | "--macos" => set(&mut self.os, "darwin", arg)?,
            "--windows" => set(&mut self.os, "windows", arg)?,
            "--wasm" => set(&mut self.os, "wasm", arg)?,
            "--amd64" | "--x86_64" => set(&mut self.arch, "x86_64", arg)?,
            "--arm64" | "--aarch64" => set(&mut self.arch, "aarch64", arg)?,
            "--musl" => {
                if self.musl {
                    return Err("Wiederholte ABI-Auswahl --musl.".into());
                }
                self.musl = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn resolve(&self, host: &str) -> Result<Option<String>, String> {
        if let Some(triple) = self.triple {
            if self.os.is_some() || self.arch.is_some() || self.musl {
                return Err("--target ist exklusiv mit OS-, CPU- und ABI-Flags.".into());
            }
            return Ok(Some(triple.into()));
        }
        if self.os == Some("wasm") {
            if self.arch.is_some() || self.musl {
                return Err("--wasm kann nicht mit nativer CPU oder ABI kombiniert werden.".into());
            }
            return Ok(Some("wasm32-wasip1".into()));
        }
        if self.os.is_none() && self.arch.is_none() && !self.musl {
            return Ok(None);
        }
        let (host_arch, host_os, host_abi) = match host.split_once('-') {
            Some((arch, "unknown-linux-gnu")) => (arch, "linux", "gnu"),
            Some((arch, "unknown-linux-musl")) => (arch, "linux", "musl"),
            Some((arch, "apple-darwin")) => (arch, "darwin", ""),
            Some((arch, "pc-windows-msvc")) => (arch, "windows", ""),
            _ => {
                return Err(format!(
                    "Host `{host}` außerhalb der Zielmatrix; nutze --target."
                ));
            }
        };
        let os = self.os.unwrap_or(host_os);
        let arch = self.arch.unwrap_or(host_arch);
        if self.musl && os != "linux" {
            return Err("--musl ist nur für Linux gültig.".into());
        }
        let triple = match os {
            "linux" => {
                // A CPU-only selection retains the host ABI. An explicit
                // Linux selection uses GNU unless --musl is also present.
                let abi = if self.musl {
                    "musl"
                } else if self.os.is_none() {
                    host_abi
                } else {
                    "gnu"
                };
                format!("{arch}-unknown-linux-{abi}")
            }
            "darwin" => format!("{arch}-apple-darwin"),
            "windows" => format!("{arch}-pc-windows-msvc"),
            _ => unreachable!("OS flags are validated by take"),
        };
        if !TARGETS.contains(&triple.as_str()) {
            return Err(format!(
                "Ziel `{triple}` nicht unterstützt; siehe --list-targets."
            ));
        }
        Ok(Some(triple))
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        let Some(target) = self.resolve(COMPILED_TARGET)? else {
            // Unqualified invocations retain the existing host behavior.
            return Ok(());
        };
        if target != COMPILED_TARGET || target.starts_with("wasm32-") {
            return Err(format!(
                "Ziel `{target}` nicht verfügbar: check/build unterstützen nur den nativen Host `{COMPILED_TARGET}`. Benötigt: {}. Kein Host-Fallback.",
                requirements(&target)
            ));
        }
        let host = rustc_host()?;
        if host != COMPILED_TARGET {
            return Err(format!(
                "Ziel `{target}` nicht verfügbar: rustc-Host `{host}` stimmt nicht mit Phos-Host `{COMPILED_TARGET}` überein. Kein Host-Fallback."
            ));
        }
        if std_component(&target) != Some(true) {
            return Err(format!(
                "Rust-std-Komponente für `{target}` fehlt oder konnte nicht geprüft werden."
            ));
        }
        Ok(())
    }
}

fn rustc_host() -> Result<String, String> {
    let output = phos::timings::rustc_target_probe(Command::new("rustc").arg("-vV"))
        .map_err(|e| format!("rustc-Host nicht überprüfbar: {e}"))?;
    if !output.status.success() {
        return Err("rustc-Host nicht überprüfbar (-vV fehlgeschlagen).".into());
    }
    let text = std::str::from_utf8(&output.stdout)
        .map_err(|_| "rustc-Host nicht überprüfbar (ungültige Ausgabe).")?;
    let mut hosts = text.lines().filter_map(|line| line.strip_prefix("host: "));
    let host = hosts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("rustc-Host fehlt.")?;
    if hosts.next().is_some() {
        return Err("rustc-Host mehrdeutig.".into());
    }
    Ok(host.into())
}

fn std_component(target: &str) -> Option<bool> {
    let output = phos::timings::rustc_target_probe(Command::new("rustc").args([
        "--print",
        "target-libdir",
        "--target",
        target,
    ]))
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&output.stdout)
        .ok()?
        .trim_end_matches(['\r', '\n']);
    if text.is_empty() {
        return None;
    }
    match fs::read_dir(PathBuf::from(text)) {
        Ok(mut entries) => Some(entries.any(|entry| {
            let Ok(entry) = entry else {
                return false;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("libstd-") && name.ends_with(".rlib") && entry.path().is_file()
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

fn requirements(target: &str) -> &'static str {
    if target.ends_with("apple-darwin") {
        "Apple SDK und Ziel-Linker"
    } else if target.ends_with("windows-msvc") {
        "Windows SDK, Importbibliotheken und MSVC-Linker"
    } else if target.ends_with("linux-musl") {
        "musl-Zielbibliotheken, Sysroot und Linker"
    } else if target.ends_with("linux-gnu") {
        "GNU-Zielbibliotheken, Sysroot und Linker"
    } else if target == "wasm32-wasip1" {
        "WASI-Preview-1-Target und Linker"
    } else {
        "freistehendes WASM-Target und passender Runtime-Vertrag"
    }
}

pub(super) fn list() {
    let rustc = rustc_host().unwrap_or_else(|_| "unbekannt".into());
    println!("Phos-Host: {COMPILED_TARGET}\nrustc-Host: {rustc}");
    println!(
        "Aliase: --linux --darwin/--macos --windows --amd64/--x86_64 --arm64/--aarch64 --musl --wasm (WASI)"
    );
    for target in TARGETS {
        let std = std_component(target);
        let component = match std {
            Some(true) => "vorhanden",
            Some(false) => "fehlt",
            None => "unbekannt",
        };
        let status = if target == COMPILED_TARGET
            && target == rustc
            && std == Some(true)
            && !target.starts_with("wasm32-")
        {
            "nativer Host; SDK/Linker erst beim Build geprüft"
        } else {
            "check/build nicht verfügbar (kein Host-Fallback)"
        };
        println!(
            "{target}\tRust-std: {component}\t{status}\t{}",
            requirements(target)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(flags: &[&str], host: &str) -> Result<Option<String>, String> {
        let mut selection = Selection::default();
        let mut args = flags.iter().copied();
        while let Some(arg) = args.next() {
            assert!(selection.take(arg, &mut args)?);
        }
        selection.resolve(host)
    }

    #[test]
    fn aliases_canonicalize_without_changing_the_default() {
        let host = TARGETS[0];
        assert_eq!(resolve(&[], "unlisted").unwrap(), None);
        for (flags, expected) in [
            (&["--linux", "--amd64"][..], TARGETS[0]),
            (&["--arm64", "--linux"], TARGETS[1]),
            (&["--musl", "--x86_64"], TARGETS[2]),
            (&["--musl", "--aarch64"], TARGETS[3]),
            (&["--darwin"], TARGETS[4]),
            (&["--macos", "--arm64"], TARGETS[5]),
            (&["--windows"], TARGETS[6]),
            (&["--windows", "--aarch64"], TARGETS[7]),
            (&["--wasm"], TARGETS[8]),
            (&["--target", TARGETS[9]], TARGETS[9]),
        ] {
            assert_eq!(resolve(flags, host).unwrap().as_deref(), Some(expected));
        }
        assert_eq!(
            resolve(&["--arm64"], TARGETS[2]).unwrap().as_deref(),
            Some(TARGETS[3])
        );
        assert_eq!(
            resolve(&["--linux"], TARGETS[2]).unwrap().as_deref(),
            Some(TARGETS[0])
        );
        assert_eq!(
            resolve(&["--wasm"], "unlisted").unwrap().as_deref(),
            Some(TARGETS[8])
        );
        assert!(resolve(&["--arm64"], "unlisted").is_err());
    }

    #[test]
    fn conflicts_fail_including_repeated_equivalent_aliases() {
        for flags in [
            &["--linux", "--windows"][..],
            &["--wasm", "--musl"],
            &["--darwin", "--musl"],
            &["--target", TARGETS[0], "--amd64"],
            &["--amd64", "--x86_64"],
            &["--musl", "--musl"],
            &["--target", "unknown"],
            &["--target", "--linux"],
            &["--target"],
        ] {
            assert!(resolve(flags, TARGETS[0]).is_err(), "{flags:?}");
        }
    }
}
