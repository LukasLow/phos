use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};

pub const SKILL: &str = r##"phos init <name> | phos init .

Legt ein Projekt mit main.phos, phos.toml und einer .gitignore für .dist/ an.
Mit phos init meinproj erstellst du ein neues Verzeichnis. Wechsle für einen
bestehenden Ordner hinein und verwende phos init . Der Ordnername wird zum
Projektnamen. Zulässig sind ASCII-Buchstaben, Ziffern, Bindestrich und Unterstrich.

    phos init meinproj
    cd meinproj
    phos run ./main.phos

Die Ausgabe lautet Hello World. Das Manifest enthält name = "meinproj" und
ein Ziel [prod.meinproj] mit main = "./main.phos". Siehe phos skill prod.
Eine bestehende .gitignore bleibt erhalten. Bei einem vorhandenen Manifest
oder main.phos bricht init ab, ohne diese Dateien zu überschreiben."##;

pub fn run(args: &[String]) -> Result<(), String> {
    let [arg] = args else {
        return Err(SKILL.into());
    };
    if matches!(arg.as_str(), "-h" | "--help") {
        println!("{SKILL}");
        return Ok(());
    }
    let dir = if arg == "." {
        std::env::current_dir().map_err(|e| e.to_string())?
    } else {
        if arg.is_empty() || arg.starts_with('-') || arg.contains(['/', '\\']) {
            return Err(SKILL.into());
        }
        arg.into()
    };
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err("Ungültiger Projektname. Verwende A-Z, a-z, Ziffern, _ oder -.".into());
    }
    if arg != "." {
        fs::create_dir(&dir).map_err(|e| {
            format!(
                "Ordner {}: {e}. Für bestehende Ordner dort phos init . ausführen.",
                dir.display()
            )
        })?;
    }
    create_project(&dir, name).map_err(|e| format!("Projekt {}: {e}", dir.display()))?;
    println!("Projekt {name} angelegt. Im Projektordner mit phos run ./main.phos starten.");
    Ok(())
}

fn create_project(dir: &Path, name: &str) -> io::Result<()> {
    let manifest = format!("name = \"{name}\"\n\n[prod.{name}]\nmain = \"./main.phos\"\n");
    let files = [
        ("phos.toml", manifest.as_str()),
        ("main.phos", include_str!("init/static/main.phos")),
    ];
    for file in ["phos.toml", "main.phos"] {
        match fs::symlink_metadata(dir.join(file)) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{file} existiert bereits"),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    for (file, body) in files {
        File::create_new(dir.join(file))?.write_all(body.as_bytes())?;
    }
    match File::create_new(dir.join(".gitignore")) {
        Ok(mut file) => file.write_all(b".dist/\n"),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}
