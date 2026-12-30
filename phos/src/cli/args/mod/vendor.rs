use phos::cache::resolve_cache_dir;
use phos::manifest::discover_manifest;
use std::path::Path;

pub const SKILL: &str = "phos mod vendor
Kopiert die fixierten Git-Pakete nach vendor/phos/ für Offline-Builds. Fehlende Commits lädt Phos bei Bedarf nach.
Führe den Befehl nach Versionswechseln erneut aus. Lokale Pfadabhängigkeiten bleiben an ihrem ursprünglichen Ort.";

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err(SKILL.into());
    }
    let manifest = discover_manifest(Path::new("."))?;
    let cache = resolve_cache_dir().map_err(|e| e.to_string())?;
    let count = phos::packages::vendor(manifest, &cache).map_err(|e| e.to_string())?;
    println!("{count} Git-Pakete für Offline-Builds bereit");
    Ok(())
}
