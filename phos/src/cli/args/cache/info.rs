use phos::cache::{dir_size_bytes, format_bytes, resolve_cache_dir};

pub const SKILL: &str = r##"phos cache info

Zeigt Phos-Home, Cache-Verzeichnis, Compilerversion und belegten Speicher.
PHOS_HOME wählt das Stammverzeichnis, standardmäßig ~/.phos. Der Cache
liegt darunter in cache/. Verwende ein eigenes vertrauenswürdiges Verzeichnis.

Unter cache/caches/<Paket>/<Profil>/tree-<ID>/ entsprechen die Pfade den
Quellen relativ zur phos.toml. Eine Datei wie src/json.phos wird im Cache
zum Ordner für Fingerprints und Build-Ausgaben. Tests haben darin unter
tests/ eigene Ordner je Name und Vorkommen.

phos --version und phos -V zeigen die gleiche Compilerkennung. Sie enthält
den Git-Stand beim Bauen oder eine Quellkennung für ein Archiv ohne Git.
Ein anderes Projektprofil ändert die Compilerkennung nicht."##;

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err(SKILL.into());
    }
    let home = phos::dotphos::home().map_err(|e| e.to_string())?;
    let dir = resolve_cache_dir().map_err(|e| e.to_string())?;
    println!(
        "PHOS_HOME: {}\nCache:     {}\nCompiler:  {}\nGröße:     {}",
        home.display(),
        dir.display(),
        phos::version::display(),
        format_bytes(dir_size_bytes(&dir))
    );
    Ok(())
}
