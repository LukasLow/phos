use super::target::Target;
use super::target_selection;
use phos::cache::format_bytes;
use phos::comptime::NativeLto;
use phos::driver::{BuildStats, CompileError, Driver};
use std::path::Path;

pub const SKILL: &str = r##"phos build [datei.phos|--file PFAD|projekt[:modul]|.] [-p profil] [Zielauswahl] [--lto off|thin] [-o pfad] [--timings] | phos build --list-targets
Mit --file PFAD liest Phos die angegebene Datei unabhängig von ihrer Endung.
Importierte Module behalten die Endung .phos.

Erzeugt ein Programm oder eine Bibliothek, ohne das Ergebnis zu starten.
Dafür brauchst du rustc und einen Systemlinker, bei C-Interop außerdem cc und ar.
Ohne Ziel gilt main.phos, ersatzweise __init__.phos. Der explizite Pfad .
wählt ausschließlich __init__.phos im aktuellen Ordner.

    phos build ./main.phos -p prod -o ./programm
    phos build meinproj:main --timings

-o legt den Ausgabepfad fest. Sonst nennt die Ausgabe den Artefaktpfad.
Bei einem expliziten Dateipfad ist das Manifest optional. Für Projektmodule
wie meinproj:main wechsle in den Ordner mit phos.toml.

-p wählt das Profil vor dem default_profile des Manifests. Ohne beides gilt dev.
Dev und Prod verwenden getrennte Cacheeinträge. Bei lokalen ausführbaren
Prod-Zielen verwenden build und run standardmäßig ThinLTO. --lto thin wählt
denselben Cacheeintrag wie der Standard. --lto off deaktiviert die Optimierung
zur Linkzeit. Optimierungsstufe 3 und Überlaufprüfungen bleiben aktiv.
Bibliotheksziele und andere Profile akzeptieren keine explizite --lto-Option.
Zielauswahl: --target TRIPLE oder --linux/--darwin/--macos/--windows,
--amd64/--x86_64/--arm64/--aarch64 und optional --musl; --wasm bezeichnet
WASI Preview 1. Nur der übereinstimmende native Host ist nutzbar.
Andere Ziele einschließlich WASM werden ohne Host-Fallback abgelehnt.
Mit phos build --list-targets siehst du die lokale Zielübersicht.

Zu den Phasenzeiten siehe phos skill check."##;

pub fn run(args: &[String]) -> Result<(), CompileError> {
    if args == ["--list-targets"] {
        target_selection::list();
        return Ok(());
    }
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
