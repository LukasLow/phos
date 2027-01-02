use super::target::Target;
use phos::cache::format_bytes;
use phos::driver::{CompileError, Driver};

pub const SKILL: &str = r##"phos check [.|ordner|datei.phos|--file PFAD] [-p profil] [--timings]
Mit --file PFAD liest Phos die angegebene Datei unabhängig von ihrer Endung.
Importierte Module behalten die Endung .phos.

Prüft den Einstieg und seine Abhängigkeiten. Ohne Ziel gilt der aktuelle
Ordner. Bei einem Dateipfad beginnt die Suche nach phos.toml an der Datei.
Ein vorhandenes fehlerhaftes Manifest meldet Phos auch für einzelne Skripte.
Mit -p prod prüfst du die in diesem Profil aktiven comptime-Zweige.

    phos check ./main.phos
    phos check . -p prod --timings

Bei check, build und test schreibt --timings die Compilerzeiten und
Cacheentscheidungen auf stderr. Für vollständige Messwerte berechnet Phos
Fingerprints und erzeugt den Rust-Code dabei seriell. Inklusive Phasenzeiten enthalten die Laufzeit
ihrer Unterphasen. Addiere sie daher nicht. Die rustc-Zähler unterscheiden
Versionsabfragen, Übersetzungen ohne Programm-Link und Übersetzungen mit Link.
Ohne --timings kann check bis zu zwei unabhängige Blattmodule parallel prüfen.
Erfolgreiche unabhängige Prüfungen bleiben auch bei einem anderen Fehler im Cache;
gemeldet wird der erste Fehler in Modulreihenfolge. Die angezeigte rustc-Zeit
summiert die Aufrufe, deren Laufzeiten sich überschneiden können.
Eine eigene Linkzeit wird nicht geschätzt. Für die Laufzeit des fertigen
Programms nutze phos skill bench."##;

pub fn run(args: &[String]) -> Result<(), CompileError> {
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
