//! Resolve file-local definitions and relative template imports before expansion.
use super::{block_end, dedent, ident, indent};
use crate::timings::fs;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

pub(super) struct Definition {
    pub(super) file: PathBuf,
    pub(super) line: usize,
    pub(super) name: String,
    pub(super) body: crate::interpreter::Build,
}
type Scope = HashMap<String, Rc<Definition>>;
#[derive(Default)]
pub(super) struct Module {
    pub(super) scope: Scope,
    private: HashSet<String>,
    pub(super) lines: Vec<String>,
}

fn insert(scope: &mut Scope, key: String, def: Rc<Definition>) -> Result<(), String> {
    if key == "embed" || scope.insert(key.clone(), def).is_some() {
        return Err(format!("Mehrdeutiges oder reserviertes templ {key}"));
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Loader {
    active: HashSet<PathBuf>,
    pub(super) ordinary_export: bool,
    pub(super) modules: HashMap<PathBuf, Module>,
}
impl Loader {
    pub(super) fn load(
        &mut self,
        path: &Path,
        source: &str,
        export_root: Option<&Path>,
    ) -> Result<(), String> {
        if self.ordinary_export
            && (source.contains('@')
                || source
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| matches!(word, "templ" | "comptime")))
        {
            return Err(
                "Templates und Comptime in externen Exportpaketen noch nicht unterstützt.".into(),
            );
        }
        if self.modules.contains_key(path) {
            return Ok(());
        }
        if export_root.is_some() && self.active.len() + self.modules.len() >= 128 {
            return Err("Zu viele Template-Quellen beim Export.".into());
        }
        if self.active.len() >= 128 {
            return Err("Zu tief verschachtelte Template-Importe".into());
        }
        if !self.active.insert(path.to_owned()) {
            return Err(format!("Zyklischer Template-Import bei {}", path.display()));
        }
        let lines: Vec<_> = crate::api::code_lines(source).collect();
        let mut m = Module {
            lines: source.lines().map(str::to_owned).collect(),
            ..Module::default()
        };
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i].split('#').next().unwrap().trim_end();
            if let Some(head) = line.strip_prefix("templ ") {
                let name = head
                    .strip_suffix(':')
                    .map(str::trim)
                    .filter(|n| ident(n))
                    .ok_or_else(|| format!("{}:{}: erwartet templ name:", path.display(), i + 1))?;
                let end = block_end(&lines, i + 1, 0);
                let raw: Vec<_> = m.lines[i + 1..end].iter().map(String::as_str).collect();
                let body = dedent(&raw);
                let body = crate::interpreter::validate(&body)
                    .map_err(|e| format!("templ {name} [{}:{}]: {e}", path.display(), i + 1))?;
                insert(
                    &mut m.scope,
                    name.into(),
                    Rc::new(Definition {
                        file: path.into(),
                        line: i + 1,
                        name: name.into(),
                        body,
                    }),
                )?;
                m.lines[i..end].fill(String::new());
                i = end;
                continue;
            }
            let words: Vec<_> = line.split_whitespace().collect();
            if indent(line) == 0
                && let Some((module, alias, symbol)) = match words.as_slice() {
                    ["import" | "include", p] => Some((*p, None, None)),
                    ["import" | "include", p, "as", a] => Some((*p, Some(*a), None)),
                    ["from", p, "import" | "include", s] => Some((*p, None, Some(*s))),
                    _ => None,
                }
                && let Some(name) = module.strip_prefix('.').filter(|n| ident(n))
            {
                let parent = path.parent().unwrap();
                let dep = crate::source::module_file_with_policy(
                    parent,
                    &[name.to_owned()],
                    || format!("Mehrdeutiger Modul-Import {name}"),
                    export_root,
                )?
                .ok_or_else(|| {
                    format!("{}:{}: Modul {name} nicht gefunden", path.display(), i + 1)
                })?;
                let dep = match export_root {
                    Some(root) => super::require_export_source(&dep, root)?,
                    None => dep.canonicalize().map_err(|e| e.to_string())?,
                };
                if !self.modules.contains_key(&dep) {
                    let src = match export_root {
                        Some(root) => super::read_export_text(&dep, root)?,
                        None => fs::read_to_string(&dep).map_err(|e| e.to_string())?,
                    };
                    self.load(&dep, &src, export_root)?;
                }
                let other = &self.modules[&dep];
                let template_only = !other.scope.is_empty()
                    && other.lines.iter().all(|l| {
                        matches!(
                            l.split_whitespace().next(),
                            None | Some("import" | "include" | "from")
                        ) || l.trim_start().starts_with('#')
                    });
                if let Some(sym) = symbol {
                    if let Some(d) = other
                        .scope
                        .get(sym)
                        .filter(|_| !other.private.contains(sym))
                    {
                        if words[2] == "import" {
                            m.private.insert(sym.to_owned());
                        }
                        insert(&mut m.scope, sym.into(), d.clone())?;
                        m.lines[i].clear();
                    } else if template_only {
                        return Err(format!("Unbekanntes Template {sym} in {}", dep.display()));
                    }
                } else {
                    for (key, d) in &other.scope {
                        if !key.contains(':') && !other.private.contains(key) {
                            insert(
                                &mut m.scope,
                                format!("{}:{key}", alias.unwrap_or(name)),
                                d.clone(),
                            )?;
                        }
                    }
                    if template_only {
                        m.lines[i].clear();
                    }
                }
            }
            i += 1;
        }
        self.active.remove(path);
        self.modules.insert(path.to_owned(), m);
        Ok(())
    }
}
