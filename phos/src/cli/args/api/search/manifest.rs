//! The compiler's package reader only needs the package name. Find also
//! accepts short manifests and checks ambiguous dependency declarations.
use super::quoted;
use std::collections::{HashMap, HashSet};

fn take(input: &mut &str, c: char) -> bool {
    if let Some(rest) = input.strip_prefix(c) {
        *input = rest.trim_start();
        true
    } else {
        false
    }
}
fn key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}
fn assignment(input: &mut &str) -> Result<String, String> {
    let key = if input.starts_with(['\'', '"']) {
        quoted(input)?
    } else {
        let n = input.find(|c| !key_char(c)).unwrap_or(input.len());
        let key = input[..n].to_string();
        *input = input[n..].trim_start();
        key
    };
    if key.is_empty() || !key.chars().all(key_char) || !take(input, '=') {
        return Err("Schlüssel und = erwartet".into());
    }
    Ok(key)
}

fn dependency(input: &mut &str) -> Result<Option<String>, String> {
    let mut fields = HashMap::new();
    if take(input, '{') {
        if !take(input, '}') {
            loop {
                let key = assignment(input)?;
                if fields.insert(key.clone(), quoted(input)?).is_some() {
                    return Err(format!("doppeltes Feld {key:?}"));
                }
                if take(input, '}') {
                    break;
                }
                if !take(input, ',') {
                    return Err("Komma oder } erwartet".into());
                }
            }
        }
    } else if input.starts_with(['\'', '"']) {
        quoted(input)?;
    } else {
        *input = input.trim_start_matches(key_char).trim_start();
    }
    if fields.len() != 1 {
        return Ok(None);
    }
    Ok(fields.remove("path").filter(|p| {
        !p.is_empty()
            && p.trim() == p
            && !p.contains(['\\', ':'])
            && !p.contains("//")
            && !p.contains(char::is_control)
    }))
}

#[derive(Default)]
struct Parser {
    section: String,
    tables: HashSet<String>,
    keys: HashSet<(String, String)>,
}

impl Parser {
    fn line(&mut self, mut input: &str) -> Result<Option<(String, Option<String>)>, String> {
        if input.contains(|c: char| c.is_control() && c != '\t') {
            return Err("ungültiges Zeichen im Manifest".into());
        }
        input = input.trim_start();
        let mut dep = None;
        if input.is_empty() || input.starts_with('#') {
            return Ok(None);
        }
        if take(&mut input, '[') {
            let (section, rest) = input.split_once(']').ok_or("Ungültiger Tabellenkopf")?;
            let section = section.trim();
            if !matches!(section, "deps" | "project" | "package")
                && !section
                    .strip_prefix("deps.")
                    .is_some_and(phos::manifest::valid_name)
                && !section
                    .strip_prefix("prod.")
                    .is_some_and(phos::manifest::valid_name)
            {
                return Err(format!("unbekannte Tabelle {section:?}"));
            }
            if !self.tables.insert(section.into()) {
                return Err(format!("doppelte Tabelle {section:?}"));
            }
            self.section = section.into();
            input = rest.trim_start();
        } else {
            let name = assignment(&mut input)?;
            if !self.keys.insert((self.section.clone(), name.clone())) {
                return Err(format!("doppelter Eintrag {name:?}"));
            }
            match (self.section.as_str(), name.as_str()) {
                ("deps", _) => dep = Some((name, dependency(&mut input)?)),
                (section, "path") if section.starts_with("deps.") => {
                    let alias = section.trim_start_matches("deps.").to_owned();
                    if !self.keys.insert(("deps".into(), alias.clone())) {
                        return Err(format!("doppelter Eintrag {alias:?}"));
                    }
                    dep = Some((alias, Some(quoted(&mut input)?)));
                }
                (section, "main" | "output") if section.starts_with("prod.") => {
                    quoted(&mut input)?;
                }
                ("", "schema") => {
                    if !take(&mut input, '1') {
                        return Err("schema muss 1 sein".into());
                    }
                }
                ("project", "name" | "entry")
                | ("package", _)
                | ("", "name" | "namespace" | "default_profile") => {
                    let value = quoted(&mut input)?;
                    if value.is_empty() || value.trim() != value || value.contains(char::is_control)
                    {
                        return Err(format!("ungültiger Wert für {name}"));
                    }
                    if name == "entry"
                        && (!phos::source::is_source(std::path::Path::new(&value))
                            || value.starts_with('/')
                            || value.contains(['\\', ':'])
                            || value.split('/').any(|s| s == ".." || s.is_empty()))
                    {
                        return Err("relativer .phos-Pfad innerhalb des Projekts erwartet".into());
                    }
                }
                _ => return Err(format!("unbekannter Eintrag {name:?}")),
            }
        }
        if !input.is_empty() && !input.starts_with('#') {
            return Err("unerwarteter Text am Zeilenende".into());
        }
        Ok(dep)
    }
}

pub(super) fn read(
    data: &str,
    mut add: impl FnMut(String, Option<&str>) -> Result<(), String>,
) -> Result<(), String> {
    let mut parser = Parser::default();
    for (index, line) in data.lines().enumerate() {
        let at = format!("phos.toml:{}", index + 1);
        if let Some((alias, path)) = parser.line(line).map_err(|e| format!("{at}: {e}"))?
            && let Err(e) = add(alias, path.as_deref())
        {
            eprintln!("{at}: {}", super::output::clean(&e));
        }
    }
    Ok(())
}
