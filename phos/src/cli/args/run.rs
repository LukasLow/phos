use super::target::Target;
use phos::cache::resolve_cache_dir;
use phos::comptime::{BuildContext, NativeLto};
use phos::driver::{CompileError, Driver};
use std::process::ExitCode;

pub const SKILL: &str = r##"phos run <datei.phos|--file PFAD|projekt[/modul]|quelle[@version]> [--bin modul] [-p profil] [--lto off|thin] [-- argumente...]
quelle@current wählt einmalig den Commit des Standardbranches.
--bin cmd:server wählt cmd/server.phos oder cmd/server/__init__.phos.
Als Quelle verwendet . das lokale Projekt. Jedes Programm braucht def main().
Mit --file PFAD liest Phos die angegebene Datei unabhängig von ihrer Endung.
Importierte Module behalten die Endung .phos.

Baut und startet das Programm an def main(). Nach -- folgen die Argumente
für das Programm. Prüfe vor dem Start, welche Daten es lesen oder ändern kann.

    phos run ./main.phos
    phos run meinproj/main -p prod -- eins zwei

Für einzelne Skripte genügt ein Dateipfad. Ohne phos.toml bildet der
Dateiordner die Wurzel für relative Importe. Ein Projektname oder externe
Abhängigkeiten im Quelltext erfordern ein Manifest. Phos erzeugt dafür
kein Hilfsmanifest. Gleichnamige Skripte in verschiedenen Ordnern haben
eigene Cacheeinträge.

Für lokale Prod-Programme, auch . mit --bin, gilt ThinLTO wie bei phos build.
Git-Quellen akzeptieren keine --lto-Option. Sie können nativen Code ausführen. Verwende
nur vertrauenswürdige Pakete. Zur Quellangabe siehe phos skill packages."##;

pub fn run(args: &[String], forward: &[String]) -> Result<ExitCode, CompileError> {
    let target = Target::parse("run", args)?;
    let local_bin = target.bin.is_some() && target.path == std::path::Path::new(".");
    let artifact = if !target.file
        && (local_bin
            || target.path.to_string_lossy().contains('#')
            || (!target.path.exists()
                && target
                    .path
                    .to_string_lossy()
                    .trim_start_matches("https://")
                    .split_once('/')
                    .is_some_and(|(host, _)| {
                        host.contains('.')
                            && !host.starts_with('.')
                            && !phos::source::is_source(target.path)
                    })))
        && !(phos::source::is_source(target.path) && target.path.is_file())
    {
        if !local_bin && target.lto.is_some() {
            return Err(CompileError::Frontend(
                "--lto unterstützt nur lokale Prod-Programmziele.\n".into(),
            ));
        }
        let cache = resolve_cache_dir().map_err(|e| CompileError::Io(e.to_string()))?;
        let (_, graph) =
            phos::packages::program(&cache, &target.path.to_string_lossy(), target.bin)
                .map_err(|e| CompileError::Frontend(format!("Fehler: {e}\n")))?;
        let mut ctx = BuildContext::for_host(target.profile.or(graph.profile()).unwrap_or("dev"));
        ctx.lto = target.lto;
        let entry = graph.entry().to_owned();
        let driver = Driver::with_cache_dir(cache)?;
        let driver = if local_bin {
            driver.with_default_prod_lto(NativeLto::Thin)
        } else {
            driver
        };
        driver.leased_executable(&entry, Some(graph), &ctx, None)?
    } else {
        if target.bin.is_some() {
            return Err(CompileError::Frontend(
                "--bin benötigt . oder eine Git-Quelle.\n".into(),
            ));
        }
        let ctx = target.context("run")?;
        Driver::new()?
            .with_file_target(target.file)
            .with_default_prod_lto(NativeLto::Thin)
            .leased_executable(target.path, None, &ctx, None)?
    };
    let status = std::process::Command::new(artifact.path())
        .args(forward)
        .status()
        .map_err(|e| CompileError::Io(e.to_string()))?;
    Ok(ExitCode::from(
        status.code().and_then(|n| n.try_into().ok()).unwrap_or(1),
    ))
}
