#[path = "search/builtins.rs"]
mod builtins;
#[path = "search/manifest.rs"]
mod manifest;
#[path = "search/output.rs"]
mod output;
#[path = "search/quoted.rs"]
mod quoted;
#[path = "search/sources.rs"]
mod sources;
#[path = "search/symbols.rs"]
pub(super) mod symbols;

use quoted::quoted;

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Core,
    Stdlib,
    Deps,
    Project,
}
impl Source {
    fn name(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Stdlib => "stdlib",
            Self::Deps => "deps",
            Self::Project => "project",
        }
    }
}

struct Hit {
    source: Source,
    kind: &'static str,
    name: String,
    description: String,
    file: String,
    line: usize,
}

#[derive(Default)]
struct Options<'a> {
    source: Option<Source>,
    kind: Option<&'a str>,
    root: Option<&'a Path>,
    deps: Vec<&'a Path>,
    query: Option<String>,
    json: bool,
}

impl Options<'_> {
    fn wants(&self, source: Source) -> bool {
        self.source.is_none_or(|s| s == source)
    }
    fn matches(&self, h: &Hit) -> bool {
        self.kind.is_none_or(|k| k == h.kind)
            && self.query.as_ref().is_none_or(|q| {
                h.name.to_lowercase().contains(q) || h.description.to_lowercase().contains(q)
            })
    }
}

pub(super) const SKILL: &str = "phos api search [Suchwort] [Optionen]
  --source core|stdlib|deps|project    Herkunft einschränken
  --kind module|type|contract|def|templ|const  Art der Deklaration
  --root Ordner                        Projektwurzel vorgeben
  --dep Ordner                         Lokale Bibliothek (mehrfach möglich)
  --json                               Strukturierte Treffer für Werkzeuge

Ohne Suchwort erscheinen alle Treffer. Die Suche vergleicht Teilzeichenfolgen
in Namen, summary und description unabhängig von der Großschreibung.
Sie liest auch unfertige Dateien offline und führt keinen Projektcode aus.
Ein Treffer kann intern oder noch nicht typgeprüft sein.

phos api search --kind module --source deps
phos api search Str --source core --kind type
phos api search core:compute --source core
phos api search double --source project --json
phos api search --source deps --dep ../socket --dep ../model

project beginnt bei phos.toml oder der Git-Wurzel, sonst im Arbeitsordner.
deps liest lokale und offline verfügbare Abhängigkeiten aus dem Manifest.
--dep ist relativ zum Arbeitsordner. Zitierte Namen sind Projekt oder Paketalias.
stdlib berücksichtigt PHOS_STDLIB. Bei __init__.phos entfällt der Dateiname.
Das Limit beträgt 1 MiB pro Manifest und 4 MiB pro Quelldatei.

--json liefert eine Liste mit source, kind, name, description, file und line.
Zeilen beginnen bei 1, eingebaute Namen haben Zeile 0. Ohne Treffer erscheint [].";

pub fn run(args: &[String]) -> Result<(), String> {
    let mut opts = Options::default();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--json" => opts.json = true,
            "--kind" | "--source" | "--root" | "--dep" => {
                let value = args
                    .next()
                    .filter(|v| !v.is_empty() && !v.starts_with('-'))
                    .ok_or_else(|| format!("Wert für {arg} fehlt"))?;
                match arg {
                    "--root" => opts.root = Some(Path::new(value)),
                    "--dep" => opts.deps.push(Path::new(value)),
                    "--kind"
                        if matches!(
                            value,
                            "module" | "type" | "contract" | "def" | "templ" | "const"
                        ) =>
                    {
                        opts.kind = Some(value)
                    }
                    "--kind" => {
                        return Err(format!(
                            "Unbekannte Art {value:?} (module, type, contract, def, templ, const)"
                        ));
                    }
                    _ => {
                        opts.source = Some(match value {
                            "core" => Source::Core,
                            "stdlib" => Source::Stdlib,
                            "deps" => Source::Deps,
                            "project" => Source::Project,
                            _ => {
                                return Err(format!(
                                    "Unbekannte Quelle {value:?} (core, stdlib, deps, project)"
                                ));
                            }
                        })
                    }
                }
            }
            _ if !arg.starts_with('-') && opts.query.is_none() => {
                opts.query = Some(arg.to_lowercase())
            }
            _ => {
                return Err(format!(
                    "Unerwartetes Argument {arg:?}, siehe phos api search --help"
                ));
            }
        }
    }
    let mut hits = Vec::new();
    sources::search(&opts, |mut hit| {
        if opts.matches(&hit) {
            // Search the whole guide, but keep the result list to one line per module.
            if hit.kind == "module"
                && let Some(end) = hit.description.find('\n')
            {
                hit.description.truncate(end);
            }
            hits.push(hit)
        }
    })?;
    hits.sort_by(|a, b| {
        (a.source, &a.name, &a.file, a.line).cmp(&(b.source, &b.name, &b.file, b.line))
    });
    output::print(&hits, opts.json).map_err(|e| e.to_string())
}
