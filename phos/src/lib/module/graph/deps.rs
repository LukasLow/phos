//! Read partial and legacy [deps] declarations for offline unresolved nodes.
use super::{CompileError, io};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Dependency {
    pub path: String,
    pub repo: String,
    pub version: String,
}

fn field(dep: &mut Dependency, key: &str, value: &str) {
    match key.trim() {
        "repo" => dep.repo = value.into(),
        "version" => dep.version = value.into(),
        "path" => dep.path = value.into(),
        _ => (),
    }
}

fn string(raw: &str) -> Option<(&str, &str)> {
    let raw = raw.trim_start();
    let quote = raw.chars().next().filter(|q| matches!(q, '"' | '\''))?;
    raw[1..].split_once(quote)
}

fn inline(mut raw: &str) -> Option<Dependency> {
    let mut d = Dependency::default();
    raw = raw.strip_prefix('{')?.trim_start();
    while !raw.starts_with('}') {
        let (key, rest) = raw.split_once('=')?;
        let (value, rest) = string(rest)?;
        field(&mut d, key, value);
        raw = rest.trim_start();
        if let Some(rest) = raw.strip_prefix(',') {
            raw = rest.trim_start()
        } else if !raw.starts_with('}') {
            return None;
        }
    }
    Some(d)
}

pub(super) fn read(path: &Path) -> Result<BTreeMap<String, Dependency>, CompileError> {
    let source = fs::read_to_string(path).map_err(io)?;
    let mut section = "";
    let mut deps = BTreeMap::new();
    for line in source.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line
                .split('#')
                .next()
                .unwrap()
                .trim()
                .trim_matches(['[', ']'])
                .trim();
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_matches(['"', '\'']);
        if section == "deps" {
            if let Some(spec) = crate::manifest::string_value(value) {
                let (repo, version) = spec.split_once('@').unwrap_or((spec, ""));
                deps.insert(
                    key.into(),
                    Dependency {
                        repo: repo.into(),
                        version: version.into(),
                        ..Default::default()
                    },
                );
            } else if let Some(dep) = inline(value.trim()) {
                deps.insert(key.to_owned(), dep);
            }
        } else if let Some(name) = section.strip_prefix("deps.")
            && let Some((value, _)) = string(value)
        {
            field(
                deps.entry(name.trim_matches(['"', '\'']).to_owned())
                    .or_default(),
                key,
                value,
            );
        }
    }
    Ok(deps)
}
