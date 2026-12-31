use super::sources::{files, module, read};
use phos::api::Contract;
use std::{collections::BTreeMap, path::Path};

pub(super) const SKILL: &str = r##"phos api diff ALT NEU

Vergleicht die aktiven API-Verträge zweier lokaler Dateien oder Verzeichnisse
ohne Build oder Netzwerkzugriff. Bei Dateien zählt der Name der Deklaration,
bei Verzeichnissen zusätzlich der relative Modulpfad.

    phos api diff ./vorher ./nachher

+ steht für neue, - für entfernte und ~ für geänderte Verträge. Entscheidend
sind Signatur, Fehler und deklarierte Berechtigungen. Eine Änderung allein
an Texten, Beispielen, Tests oder Versionsnummern gilt als unveränderte API.
Eine zur bisherigen Signatur passende removed-Deklaration im neuen Stand
liefert den Migrationshinweis.

Exit-Code 0 bei gleichen APIs, 1 bei Unterschieden und 2 bei Eingabefehlern."##;

#[derive(Default)]
struct Snapshot {
    active: BTreeMap<String, Contract>,
    history: BTreeMap<String, Vec<Contract>>,
}
fn snapshot(root: &Path) -> Result<Snapshot, String> {
    let mut snapshot = Snapshot::default();
    for path in files(root)? {
        let (_, program) = read(&path)?;
        for api in program.apis {
            let key = if root.is_file() {
                api.name.clone()
            } else {
                let id = module(root, &path);
                if id.is_empty() {
                    api.name.clone()
                } else {
                    format!("{id}:{}", api.name)
                }
            };
            if api.removed.is_some() {
                snapshot.history.entry(key).or_default().push(api);
            } else if snapshot.active.insert(key.clone(), api).is_some() {
                return Err(format!("Mehrdeutige API {key}"));
            }
        }
    }
    Ok(snapshot)
}

pub fn run(args: &[String]) -> Result<bool, String> {
    let [old, new] = args else {
        return Err("Zwei Quellen erwartet (alt und neu)".into());
    };
    if args.iter().any(|a| a.starts_with('-')) {
        return Err("Ungültige Option".into());
    }
    let old = snapshot(Path::new(old))?;
    let mut new = snapshot(Path::new(new))?;
    let mut same = true;
    for (key, before) in old.active {
        if let Some(after) = new.active.remove(&key) {
            if before.signature == after.signature
                && before.errors == after.errors
                && before.permissions == after.permissions
            {
                continue;
            }
            println!(
                "~ {key}: {} (errors {}) -> {} (errors {})",
                before.signature, before.errors, after.signature, after.errors
            );
            for permission in after.permissions.difference(&before.permissions) {
                println!("  + permission {permission}");
            }
            for permission in before.permissions.difference(&after.permissions) {
                println!("  - permission {permission}");
            }
        } else {
            println!("- {key}: {}", before.signature);
        }
        same = false;
        if let Some(history) = new.history.get(&key) {
            for api in history.iter().filter(|a| a.signature == before.signature) {
                println!(
                    "  removed {}: {}",
                    api.removed.as_deref().unwrap(),
                    api.migration.as_deref().unwrap()
                );
            }
        }
    }
    for (key, api) in new.active {
        same = false;
        println!("+ {key}: {}", api.signature);
    }
    if same {
        println!("Keine API-Unterschiede.");
    }
    Ok(same)
}
