use super::{diff, docs, search};

const SKILL: &str = "phos api docs <Importpfad>     Modul oder Deklaration nachschlagen
phos api search [Suchwort]    Verfügbare Deklarationen durchsuchen
phos api diff ALT NEU         Zwei API-Stände vergleichen";

pub fn skill(args: &[String]) -> Result<&'static str, String> {
    match args {
        [] => Ok(SKILL),
        [name] => match name.as_str() {
            "docs" => Ok(docs::SKILL),
            "search" => Ok(search::SKILL),
            "diff" => Ok(diff::SKILL),
            _ => Err(format!("Unbekanntes API-Thema {name}")),
        },
        _ => Err(SKILL.into()),
    }
}

pub fn run(args: &[String]) -> Result<bool, String> {
    if args.is_empty()
        || args
            .last()
            .is_some_and(|s| matches!(s.as_str(), "-h" | "--help"))
    {
        println!("{}", skill(&args[..args.len().saturating_sub(1)])?);
        return Ok(true);
    }
    let rest = &args[1..];
    match args[0].as_str() {
        "docs" => docs::run(rest)?,
        "search" => search::run(rest)?,
        "diff" => return diff::run(rest),
        command => return Err(format!("Unbekannter API-Befehl {command}\n{SKILL}")),
    }
    Ok(true)
}
