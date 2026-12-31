//! Read the explicit compiler-version hint without enforcing a build version.
use super::string_value;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const MAX_MANIFEST_BYTES: u64 = 1 << 20;

/// Only for explicit version display. Ordinary manifest parsing is unchanged.
/// The result is the declared base version, not the running compiler version.
pub fn declared_compiler_version(path: &Path) -> Result<String, String> {
    let error = |message: &str| format!("Fehler [{}]: {message}", path.display());
    let metadata = fs::symlink_metadata(path).map_err(|e| error(&e.to_string()))?;
    if metadata.is_symlink() || !metadata.is_file() {
        return Err(error("Reguläre phos.toml erwartet (kein Symlink)."));
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(error("phos.toml ist größer als 1 MiB."));
    }
    let file = File::open(path).map_err(|e| error(&e.to_string()))?;
    if !file
        .metadata()
        .map_err(|e| error(&e.to_string()))?
        .is_file()
    {
        return Err(error("Reguläre phos.toml erwartet."));
    }
    let mut content = String::new();
    file.take(MAX_MANIFEST_BYTES + 1)
        .read_to_string(&mut content)
        .map_err(|e| error(&e.to_string()))?;
    if content.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(error("phos.toml ist größer als 1 MiB."));
    }
    from_text(path, &content)
}

fn exact_base(value: &str) -> bool {
    let mut parts = value.split('.');
    for _ in 0..3 {
        let Some(p) = parts.next() else {
            return false;
        };
        if p.is_empty()
            || !p.bytes().all(|b| b.is_ascii_digit())
            || (p.len() != 1 && p.starts_with('0'))
            || p.parse::<u64>().is_err()
        {
            return false;
        }
    }
    parts.next().is_none()
}

// The supported manifest syntax uses single-line strings. Do not interpret
// apparent headers or keys inside unsupported multiline string literals.
fn has_multiline_open(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut quote = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(b'"') if b == b'\\' => {
                i += 2;
                continue;
            }
            Some(q) if b == q => quote = None,
            Some(_) => (),
            None if b == b'#' => break,
            None if b == b'"' || b == b'\'' => {
                if bytes.get(i + 1) == Some(&b) && bytes.get(i + 2) == Some(&b) {
                    return true;
                }
                quote = Some(b);
            }
            None => (),
        }
        i += 1;
    }
    false
}

// Recognize alternate spellings of the reserved ASCII names only. These
// spellings are rejected, not accepted as a general TOML key grammar.
fn reserved_key(raw: &str, expected: &str) -> bool {
    let raw = raw.trim();
    if raw == expected {
        return true;
    }
    if let Some(inner) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return inner == expected;
    }
    let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return false;
    };
    let mut src = inner.bytes();
    for want in expected.bytes() {
        let Some(mut item) = src.next().map(u32::from) else {
            return false;
        };
        if item == u32::from(b'\\') {
            let count = match src.next() {
                Some(b'u') => 4,
                Some(b'U') => 8,
                _ => return false,
            };
            item = 0;
            for _ in 0..count {
                let Some(digit) = src.next().and_then(|c| char::from(c).to_digit(16)) else {
                    return false;
                };
                item = (item << 4) | digit;
            }
        }
        if item != u32::from(want) {
            return false;
        }
    }
    src.next().is_none()
}

fn package_version_path(raw: &str) -> bool {
    let mut parts = raw.split('.');
    parts.next().is_some_and(|p| reserved_key(p, "package"))
        && parts.next().is_some_and(|p| reserved_key(p, "phos"))
}

fn from_text(path: &Path, text: &str) -> Result<String, String> {
    let mut section = "";
    let mut seen_package = false;
    let mut declared: Option<&str> = None;
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let error = |message: &str| {
            format!(
                "Fehler [{}:{}]: [package].phos: {message}",
                path.display(),
                index + 1
            )
        };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if has_multiline_open(line) {
            return Err(error(
                "Mehrzeilige Zeichenketten werden bei der Inspektion nicht unterstützt.",
            ));
        }
        if line.starts_with('[') {
            section = line
                .split('#')
                .next()
                .unwrap()
                .trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .ok_or_else(|| error("Ungültige Tabelle."))?
                .trim();
            let table = section
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(section)
                .trim();
            if reserved_key(table, "package") {
                if section != "package" {
                    return Err(error(
                        "Nur die ausdrückliche Tabelle [package] wird unterstützt.",
                    ));
                }
                if seen_package {
                    return Err(error("[package] ist mehrfach deklariert."));
                }
                seen_package = true;
            } else if package_version_path(table) {
                return Err(error("Die Compilerversion darf keine Tabelle sein."));
            }
            continue;
        }
        let Some((key, raw_value)) = line.split_once('=') else {
            return Err(error("Erwartet eine einzeilige Zuweisung."));
        };
        let key = key.trim();
        if section.is_empty()
            && (reserved_key(key, "phos")
                || reserved_key(key, "package")
                || package_version_path(key))
        {
            return Err(error(
                "Nur [package] mit dem Schlüssel phos wird unterstützt.",
            ));
        }
        if section != "package" {
            continue;
        }
        if key != "phos" {
            if key
                .split('.')
                .next()
                .is_some_and(|p| reserved_key(p, "phos"))
            {
                return Err(error(
                    "Nicht unterstützter Compilerversionsschlüssel; verwende phos.",
                ));
            }
            continue;
        }
        if declared.is_some() {
            return Err(error("Mehrfach deklariert."));
        }
        declared = Some(
            string_value(raw_value)
                .filter(|value| exact_base(value))
                .ok_or_else(|| {
                    error("Erwartet eine exakte numerische Basisversion, z. B. \"0.0.2\".")
                })?,
        );
    }
    declared.map(str::to_owned).ok_or_else(|| {
        format!(
            "Fehler [{}]: Kein optionaler Versionshinweis [package].phos angegeben.",
            path.display()
        )
    })
}
