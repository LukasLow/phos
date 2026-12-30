use std::{env, fs, io::Write, process::Command};

pub const SKILL: &str = "phos editor vscode
Installiert die eingebettete Erweiterung für .phos über die lokale code-CLI.
Sie enthält Syntaxfarben, Einrückungsregeln und Dateisymbole. Die Installation funktioniert offline.";
const VSIX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/phos.vsix"));

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err(SKILL.into());
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path = env::temp_dir().join(format!("phos-editor-{}-{nonce}.vsix", std::process::id()));
    let mut file = fs::File::create_new(&path).map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(VSIX).map_err(|e| e.to_string())?;
        drop(file);
        let executable = if cfg!(windows) { "code.cmd" } else { "code" };
        let status = Command::new(executable)
            .arg("--install-extension")
            .arg(&path)
            .status()
            .map_err(|e| {
                format!(
                    "VS Code konnte nicht gestartet werden. Prüfe, ob `code` im PATH liegt. {e}"
                )
            })?;
        if !status.success() {
            return Err(format!(
                "Installation der VS-Code-Erweiterung fehlgeschlagen ({status})"
            ));
        }
        Ok(())
    })();
    let _ = fs::remove_file(path);
    result
}
