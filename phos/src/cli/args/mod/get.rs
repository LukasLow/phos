use phos::cache::resolve_cache_dir;
use phos::manifest::discover_manifest;
use std::path::Path;

pub const SKILL: &str = "phos mod get <pfad|paket@current|quelle#paket[@version]>
paket@current verwendet den lokalen Workspace. quelle#paket@current wählt
einmalig den Commit des Standardbranches.
phos mod get ../phos_libs/prim_bit trägt das lokale Paket unter seinem Namen ein.
Der Pfad wird relativ zum Projektmanifest gespeichert. Lokale Änderungen
sind direkt sichtbar und benötigen weder einen Git-Tag noch einen Download.
Eine Git-Quelle hat beispielsweise die Form github.com/team/repo#database@0.5.0.
Ohne Version oder mit @latest gilt der neueste stabile Tag. Alternativ ist ein vollständiger Commit möglich. Prüfe die Änderungen an phos.toml und phos.lock und versioniere beide Dateien zusammen.";

pub fn run(args: &[String]) -> Result<(), String> {
    let [source] = args else {
        return Err(SKILL.into());
    };
    let manifest = discover_manifest(Path::new("."))?;
    let cache = resolve_cache_dir().map_err(|e| e.to_string())?;
    let spec = phos::packages::get(manifest, &cache, source).map_err(|e| e.to_string())?;
    println!("{spec}");
    Ok(())
}
