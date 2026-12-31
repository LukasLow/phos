use super::target::Target;
use super::target_selection;
use phos::cache::format_bytes;
use phos::driver::{CompileError, Driver};

pub const SKILL: &str = r##"phos check [.|ordner|datei.phos|--file PFAD] [-p profil] [Zielauswahl] [--timings] | phos check --list-targets
Mit --file PFAD liest Phos die angegebene Datei unabhängig von ihrer Endung.
Importierte Module behalten die Endung .phos.

Prüft den Einstieg und seine Abhängigkeiten. Ohne Ziel gilt der aktuelle
Ordner. Bei einem Dateipfad beginnt die Suche nach phos.toml an der Datei.
Ein vorhandenes fehlerhaftes Manifest meldet Phos auch für einzelne Skripte.
Mit -p prod prüfst du die in diesem Profil aktiven comptime-Zweige.

    phos check ./main.phos
    phos check . -p prod --timings

Zielauswahl: --target TRIPLE oder --linux/--darwin/--macos/--windows,
--amd64/--x86_64/--arm64/--aarch64 und optional --musl; --wasm bezeichnet
WASI Preview 1. Nur der übereinstimmende native Host ist nutzbar.
Andere Ziele einschließlich WASM werden ohne Host-Fallback abgelehnt.
Mit phos check --list-targets siehst du die lokale Zielübersicht.

Bei check, build und test schreibt --timings die Compilerzeiten und
Cacheentscheidungen auf stderr. Für vollständige Messwerte berechnet Phos
Fingerprints und erzeugt den Rust-Code dabei seriell. Inklusive Phasenzeiten enthalten die Laufzeit
ihrer Unterphasen. Addiere sie daher nicht. Die rustc-Zähler unterscheiden
Versionsabfragen, Zielabfragen und Übersetzungen ohne oder mit Programm-Link.
Eine eigene Linkzeit wird nicht geschätzt. Für die Laufzeit des fertigen
Programms nutze phos skill bench."##;

pub fn run(args: &[String]) -> Result<(), CompileError> {
    if args == ["--list-targets"] {
        target_selection::list();
        return Ok(());
    }
    let options = Target::parse("check", args)?;
    let ctx = options.context("check")?;
    let target = options.path;
    let driver = Driver::new()?.with_file_target(options.file);
    let stats = driver.check_with_context(target, &ctx)?;
    println!(
        "OK [{}] ({}) | module: {}/{} neu | rustc: {} ms | cache: {}",
        stats.package_name,
        target.display(),
        stats.modules_compiled,
        stats.modules_total,
        stats.rustc_ms,
        format_bytes(stats.cache_bytes)
    );
    Ok(())
}
