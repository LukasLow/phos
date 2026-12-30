use phos::{cache::resolve_cache_dir, manifest::discover_manifest, packages};
use std::path::Path;

pub const SKILL: &str = "phos mod update ALIAS
Aktualisiert eine direkte Git-Abhängigkeit auf den neuesten stabilen Tag,
auch über Versionsgrenzen hinweg. Der lokale Alias bleibt erhalten.
Prüfe phos.toml und phos.lock zusammen. Nutzt du vendor/phos/, führe
anschließend phos mod vendor aus. Lokale Pfade werden nicht verändert.";

pub fn run(args: &[String]) -> Result<(), String> {
    let [alias] = args else {
        return Err(SKILL.into());
    };
    let manifest = discover_manifest(Path::new("."))?;
    let cache = resolve_cache_dir().map_err(|e| e.to_string())?;
    let selected = packages::update(manifest, &cache, alias).map_err(|e| e.to_string())?;
    println!("{alias} = {selected}");
    Ok(())
}
