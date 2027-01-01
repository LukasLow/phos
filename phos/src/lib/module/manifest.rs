use super::{Request, Result};
use crate::manifest::{string_value, valid_name};
use std::collections::BTreeMap;

pub(super) enum Dependency {
    Current,
    Path(String),
    Git(Request),
}

fn pair(line: &str) -> Result<(&str, &str)> {
    let (name, value) = line.split_once('=').ok_or("Erwartet Name = Wert")?;
    let name = name.trim();
    if !valid_name(name) {
        return Err(format!("Ungültiger Paketname {name}").into());
    }
    Ok((name, value.trim()))
}
pub(super) fn members(text: &str) -> Result<BTreeMap<&str, &str>> {
    let mut entries = BTreeMap::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        let (key, value) = pair(line)?;
        let path = string_value(value).ok_or("Ungültige phos.workspace.toml")?;
        if !super::safe_path(path) || entries.insert(key, path).is_some() {
            return Err(
                format!("Unsicherer oder doppelter Eintrag {key} in phos.workspace.toml").into(),
            );
        }
    }
    Ok(entries)
}
pub(super) fn mapping(text: &str, name: &str) -> Result<String> {
    members(text)?
        .get(name)
        .map(|p| p.to_string())
        .ok_or_else(|| format!("{name} fehlt in phos.workspace.toml").into())
}

pub(super) fn dependencies(text: &str) -> Result<BTreeMap<String, Dependency>> {
    let mut deps = BTreeMap::new();
    let mut section = "";
    let mut seen = false;
    for line in text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        if line.starts_with('[') {
            section = line
                .split('#')
                .next()
                .unwrap()
                .trim()
                .trim_matches(['[', ']'])
                .trim();
            if section == "deps" && std::mem::replace(&mut seen, true) {
                return Err("Doppelte [deps]".into());
            }
            continue;
        }
        let (key, dep) = if section == "deps" {
            let (key, value) = pair(line)?;
            if let Some(spec) = string_value(value) {
                if spec == "current" {
                    (key, Dependency::Current)
                } else {
                    let request = Request::parse(spec)?;
                    if request.version.is_empty() {
                        return Err(
                            "Git-Abhängigkeit benötigt Version oder vollständigen Commit".into(),
                        );
                    }
                    (key, Dependency::Git(request))
                }
            } else {
                let (body, rest) = value
                    .strip_prefix('{')
                    .and_then(|v| v.split_once('}'))
                    .ok_or("Ungültige Abhängigkeit")?;
                if !rest.trim().is_empty() && !rest.trim_start().starts_with('#') {
                    return Err("Ungültige path-Abhängigkeit".into());
                }
                (key, path_dep(body.trim_end().trim_end_matches(','))?)
            }
        } else if let Some(key) = section.strip_prefix("deps.") {
            (key, path_dep(line)?)
        } else {
            continue;
        };
        if !valid_name(key) || deps.insert(key.into(), dep).is_some() {
            return Err(format!("Ungültige oder doppelte Abhängigkeit {key}").into());
        }
    }
    Ok(deps)
}
fn path_dep(line: &str) -> Result<Dependency> {
    let (key, value) = pair(line)?;
    if key != "path" {
        return Err("Erwartet path oder Quelle#Paket@Version".into());
    }
    Ok(Dependency::Path(
        string_value(value).ok_or("Ungültiger path")?.into(),
    ))
}
pub(super) fn insert(text: &str, name: &str, spec: &str) -> Result<String> {
    if let Some(existing) = dependencies(text)?.get(name) {
        if let Dependency::Git(r) = existing
            && r.id == Request::parse(spec)?.id
        {
            let mut in_deps = false;
            let mut offset = 0;
            for line in text.split_inclusive('\n') {
                if line.trim_start().starts_with('[') {
                    in_deps = line
                        .split('#')
                        .next()
                        .unwrap()
                        .trim()
                        .trim_matches(['[', ']'])
                        .trim()
                        == "deps";
                } else if in_deps
                    && let Some((key, value)) = line.split_once('=')
                    && key.trim() == name
                {
                    let start = offset + line.len() - value.trim_start().len() + 1;
                    let mut output = text.to_owned();
                    output.replace_range(start..start + r.to_string().len(), spec);
                    return Ok(output);
                }
                offset += line.len();
            }
        }
        return Err(format!("Alias {name} ist bereits belegt").into());
    }
    Ok(append_dependency(text, name, &format!("\"{spec}\"")))
}

pub(super) fn append_dependency(text: &str, name: &str, value: &str) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let row = format!("{name} = {value}{nl}");
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        pos += line.len();
        if line
            .split('#')
            .next()
            .unwrap()
            .trim()
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .is_some_and(|s| s.trim() == "deps")
        {
            let mut output = text.to_owned();
            output.insert_str(
                pos,
                &format!("{}{row}", if line.ends_with('\n') { "" } else { nl }),
            );
            return output;
        }
    }
    format!("{text}{nl}[deps]{nl}{row}")
}
