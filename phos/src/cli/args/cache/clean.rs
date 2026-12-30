pub const SKILL: &str = r##"phos cache clean [DAUER | --all]

Entfernt verwaltete Compiler-Artefakte. Die nächste Prüfung oder Übersetzung
baut fehlende Artefakte bei Bedarf neu auf.

    phos cache clean 7d

Die Dauer ist eine positive ganze Zahl von Tagen mit dem Suffix d. Ohne
Argument verwendet Phos PHOS_CACHE_TTL oder den Standard 30d. Der Wert 0
deaktiviert die zeitbasierte Bereinigung. --all bereinigt die verwalteten
Artefakte aller Projekte und Profile unabhängig vom Alter."##;

pub fn run(args: &[String]) -> Result<(), String> {
    let count = phos::cache_gc::command(args).map_err(|e| e.to_string())?;
    let unit = if count == 1 { "Datei" } else { "Dateien" };
    println!("Phos-GC: {count} {unit} entfernt");
    Ok(())
}
