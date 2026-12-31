use super::target::Target;
use phos::cache::format_bytes;
use phos::comptime::NativeLto;
use phos::driver::{BuildStats, CompileError, Driver};
use std::path::Path;

pub const SKILL: &str = r##"phos build [datei.phos|--file PFAD|projekt[:modul]|.] [-p profil] [--lto off|thin] [--opt s|z] [-o pfad] [--timings]
Mit --file PFAD liest Phos die angegebene Datei unabhängig von ihrer Endung.
Importierte Module behalten die Endung .phos.

Erzeugt ein Programm oder eine Bibliothek, ohne das Ergebnis zu starten.
Dafür brauchst du rustc und einen Systemlinker, bei C-Interop außerdem cc und ar.
Ohne Ziel gilt main.phos, ersatzweise __init__.phos. Der explizite Pfad .
wählt ausschließlich __init__.phos im aktuellen Ordner.

    phos build ./main.phos -p prod -o ./programm
    phos build meinproj:main --timings
    phos build ./main.phos -p prod --opt s --lto thin

-o legt den Ausgabepfad fest. Sonst nennt die Ausgabe den Artefaktpfad.
Bei einem expliziten Dateipfad ist das Manifest optional. Für Projektmodule
wie meinproj:main wechsle in den Ordner mit phos.toml.

-p wählt das Profil vor dem default_profile des Manifests. Ohne beides gilt dev.
Dev und Prod verwenden getrennte Cacheeinträge. Bei lokalen ausführbaren
Prod-Zielen verwenden build und run standardmäßig ThinLTO. --lto thin wählt
denselben Cacheeintrag wie der Standard. --lto off deaktiviert die Optimierung
zur Linkzeit. Ohne --opt bleibt die Prod-Optimierungsstufe 3.
--opt s oder z setzt die native Rust-Größenoptimierung unabhängig vom Profil
und von LTO; Überlaufprüfungen und profilabhängige Rust-Debug-Assertions
bleiben unverändert. Die Option garantiert keine
kleinere Datei. Ausgaben für fremde Ziele oder WASM unterstützt sie nicht.
Bibliotheksziele und andere Profile akzeptieren keine explizite --lto-Option.
Zu den Phasenzeiten siehe phos skill check."##;

pub fn run(args: &[String]) -> Result<(), CompileError> {
    let target = Target::parse("build", args)?;
    let ctx = target.context("build")?;
    let (artifact, stats) = Driver::new()?
        .with_file_target(target.file)
        .with_default_prod_lto(NativeLto::Thin)
        .build_with_context(target.path, target.output, &ctx)?;
    report(&artifact, stats);
    Ok(())
}

pub(super) fn report(artifact: &Path, stats: BuildStats) {
    println!(
        "Gebaut [{}|{}]: {} | module: {}/{} neu ({} gecacht) | rustc: {} ms | cache: {}",
        stats.package_name,
        stats.mode,
        artifact.display(),
        stats.modules_compiled,
        stats.modules_total,
        stats.modules_cached,
        stats.rustc_ms,
        format_bytes(stats.cache_bytes)
    );
}
