//! A local view of one ordinary function in actual rustc-emitted assembly.
use super::*;
use std::{cell::RefCell, io::Read};

const MAX_SOURCES: usize = 128;
const MAX_SOURCE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_ASSEMBLY_FILES: usize = 128;
const MAX_ASSEMBLY_BYTES: u64 = 32 * 1024 * 1024;

fn frontend(message: &str) -> CompileError {
    CompileError::Frontend(format!("phos asm: {message}\n"))
}

fn ordinary_ident(name: &str) -> bool {
    !name.is_empty()
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn host(ctx: &BuildContext) -> Result<(), CompileError> {
    if !cfg!(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_env = "gnu"
    )) || ctx.os != BuildContext::host_os()
        || ctx.arch != BuildContext::host_arch()
    {
        return Err(frontend(
            "Nur der native Linux-x86_64-GNU-Host wird unterstützt.",
        ));
    }
    if !matches!(ctx.profile.as_str(), "dev" | "prod") || ctx.lto.is_some() {
        return Err(frontend(
            "Nur dev oder prod mit den üblichen nativen Profilvorgaben.",
        ));
    }
    let output = Command::new("rustc")
        .args(["--version", "--verbose"])
        .output()
        .map_err(|e| frontend(&format!("rustc nicht verfügbar: {e}")))?;
    if !output.status.success()
        || !String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| line == "host: x86_64-unknown-linux-gnu")
    {
        return Err(frontend(
            "rustc muss den nativen Linux-x86_64-GNU-Host verwenden.",
        ));
    }
    Ok(())
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self, CompileError> {
        #[cfg(not(unix))]
        {
            Err(frontend(
                "Temporärer privater Cache auf diesem Host nicht unterstützt.",
            ))
        }
        #[cfg(unix)]
        {
            use std::{
                os::unix::fs::DirBuilderExt,
                sync::atomic::{AtomicU64, Ordering},
            };
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir()
                .canonicalize()
                .map_err(|e| CompileError::Io(e.to_string()))?;
            if root.to_str().is_none_or(|p| p.contains(',')) {
                return Err(frontend("Temporärer Pfad ist für rustc nicht darstellbar."));
            }
            for _ in 0..32 {
                let path = root.join(format!(
                    "phos-asm-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                    Ok(()) => return Ok(Self(path)),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(CompileError::Io(format!("Temporärer Cache: {e}"))),
                }
            }
            Err(frontend("Kein eindeutiger temporärer Cache verfügbar."))
        }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn plain_import(path: &ModulePath, names: &HashSet<String>) -> bool {
    path.root.is_none()
        && path.segments.len() == 1
        && ((path.relative_dots == 1 && names.contains(path.last_segment()))
            || (path.relative_dots == 0 && path.last_segment() == "build"))
}
fn plain_program(program: &Program, names: &HashSet<String>) -> bool {
    program.imports.iter().all(|i| plain_import(&i.path, names))
        && program
            .from_imports
            .iter()
            .all(|i| plain_import(&i.path, names))
        && program
            .items
            .iter()
            .all(|i| !matches!(i, Item::Fn(f) if f.foreign.is_some()))
        && program.comptime_ifs.iter().all(|branch| {
            branch.branches.iter().all(|(_, p)| plain_program(p, names))
                && branch
                    .else_body
                    .as_ref()
                    .is_none_or(|p| plain_program(p, names))
        })
}

// Do not use the normal target/manifest discovery before the local scope is
// known. In a fixed tree this rejects aliases and special files before reads.
// This is not a sandbox or an atomic snapshot of concurrently changed inputs.
struct LocalTarget {
    entry: PathBuf,
    root: PathBuf,
    manifest: PackageManifest,
    manifest_source: Option<String>,
}

fn path_present(path: &Path) -> Result<bool, CompileError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(CompileError::Io(e.to_string())),
    }
}

fn local_manifest(root: &Path) -> Result<Option<(PackageManifest, String)>, CompileError> {
    let path = root.join("phos.toml");
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A standalone target must not fall through to an ancestor project.
            for ancestor in root.ancestors().skip(1) {
                if path_present(&ancestor.join("phos.toml"))? {
                    return Err(frontend("Manifest muss im gewählten Quellordner liegen."));
                }
            }
            return Ok(None);
        }
        Err(e) => return Err(CompileError::Io(e.to_string())),
    };
    if !metadata.is_file() || path.canonicalize().ok().as_ref() != Some(&path) {
        return Err(frontend(
            "Manifest muss eine reguläre lokale Datei ohne Symlink sein.",
        ));
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(frontend("Manifest zu groß."));
    }
    if path_present(&root.join("phos.lock"))? || path_present(&root.join("vendor"))? {
        return Err(frontend(
            "Nur einfache lokale Projekte ohne Paketabhängigkeiten.",
        ));
    }
    let mut source = String::new();
    std::fs::File::open(&path)
        .map_err(|e| CompileError::Io(e.to_string()))?
        .take(metadata.len() + 1)
        .read_to_string(&mut source)
        .map_err(|e| CompileError::Io(e.to_string()))?;
    if source.len() as u64 != metadata.len() {
        return Err(frontend("Manifest änderte sich."));
    }
    for line in source.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line == "[package]" {
            continue;
        }
        // Package/compiler version hints are display-only metadata; they do
        // not select a compiler or introduce a source dependency.
        if !line.split_once('=').is_some_and(|(key, _)| {
            matches!(
                key.trim(),
                "name" | "namespace" | "default_profile" | "version" | "phos"
            )
        }) {
            return Err(frontend(
                "Nur einfache lokale Projekte ohne Paketabhängigkeiten.",
            ));
        }
    }
    let manifest =
        crate::manifest::parse_manifest_source(&path, &source).map_err(CompileError::Frontend)?;
    if !ordinary_ident(&manifest.name)
        || !manifest.prod.is_empty()
        || manifest.root_dir != root
        || manifest.manifest_path != path
    {
        return Err(frontend(
            "Nur einfache lokale Projekte ohne Paketabhängigkeiten.",
        ));
    }
    Ok(Some((manifest, source)))
}

impl LocalTarget {
    fn resolve(target: &Path, explicit_file: bool) -> Result<Self, CompileError> {
        let (entry, named_project) = if explicit_file || crate::source::is_source(target) {
            if !crate::source::is_source(target) {
                return Err(frontend("Nur .phos-Quelldateien."));
            }
            (
                std::path::absolute(target).map_err(|e| CompileError::Io(e.to_string()))?,
                None,
            )
        } else {
            let (project, module) = target
                .to_str()
                .and_then(|name| name.split_once(':'))
                .filter(|(project, module)| ordinary_ident(project) && ordinary_ident(module))
                .ok_or_else(|| {
                    frontend("Erwartet .phos-Datei oder projekt:modul im aktuellen Ordner.")
                })?;
            let cwd = std::env::current_dir().map_err(|e| CompileError::Io(e.to_string()))?;
            if cwd.canonicalize().ok().as_ref() != Some(&cwd) {
                return Err(frontend("Nicht eindeutiger lokaler Projektpfad."));
            }
            // A flat named module must not compete with a folder module.
            if path_present(&cwd.join(module))? {
                return Err(frontend("Nicht eindeutiger oder nicht flacher Modulpfad."));
            }
            (cwd.join(format!("{module}.phos")), Some(project))
        };
        let root = entry
            .parent()
            .ok_or_else(|| frontend("Nicht eindeutiger lokaler Quellpfad."))?
            .to_owned();
        let metadata = std::fs::symlink_metadata(&entry)
            .map_err(|_| frontend("Quelldatei fehlt oder ist nicht regulär."))?;
        if !metadata.is_file()
            || metadata.len() > MAX_SOURCE_BYTES
            || root.canonicalize().ok().as_ref() != Some(&root)
            || entry.canonicalize().ok().as_ref() != Some(&entry)
        {
            return Err(frontend(
                "Quelldatei muss regulär und ohne Symlink im gewählten Ordner liegen.",
            ));
        }
        let guarded = local_manifest(&root)?;
        let (manifest, manifest_source) = match guarded {
            Some((manifest, source)) => (manifest, Some(source)),
            None => (crate::manifest::standalone_manifest(&entry), None),
        };
        if let Some(project) = named_project
            && (manifest_source.is_none() || project != manifest.name)
        {
            return Err(frontend(
                "Benanntes Modul gehört nicht zum gewählten Projekt.",
            ));
        }
        Ok(Self {
            entry,
            root,
            manifest,
            manifest_source,
        })
    }

    fn verify(
        &self,
        manifest: &PackageManifest,
        modules: &[ParsedModule],
        inputs: &HashMap<PathBuf, String>,
    ) -> Result<(), CompileError> {
        let current = local_manifest(&self.root)?;
        if current.as_ref().map(|(_, source)| source) != self.manifest_source.as_ref()
            || manifest.name != self.manifest.name
            || manifest.default_profile != self.manifest.default_profile
            || manifest.root_dir != self.root
            || manifest.manifest_path != self.manifest.manifest_path
            || modules
                .last()
                .is_none_or(|m| Path::new(&m.hl_display) != self.entry)
            || modules
                .iter()
                .any(|m| inputs.get(Path::new(&m.hl_display)) != Some(&m.hl_source))
        {
            return Err(frontend("Lokale Eingaben oder Quellgraph änderten sich."));
        }
        Ok(())
    }
}

// Screen the bounded flat local source set before offline expansion. The
// actual compiler graph is still resolved exactly once, below.
fn screen(entry: &Path, root: &Path) -> Result<HashMap<PathBuf, String>, CompileError> {
    use crate::lexer::{TokenKind, lex};
    let mut sources = Vec::new();
    let mut names = HashSet::new();
    let mut total = 0_u64;
    for item in std::fs::read_dir(root).map_err(|e| CompileError::Io(e.to_string()))? {
        let item = item.map_err(|e| CompileError::Io(e.to_string()))?;
        let path = item.path();
        if !crate::source::is_source(&path) {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|n| n.to_str())
            .ok_or_else(|| frontend("Nicht eindeutiger Modulname."))?;
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|e| CompileError::Io(e.to_string()))?;
        if !ordinary_ident(name)
            || !metadata.is_file()
            || path.canonicalize().ok().as_ref() != Some(&path)
            || !names.insert(name.to_owned())
            || path_present(&root.join(name))?
        {
            return Err(frontend("Nicht eindeutiger lokaler Modulname oder Pfad."));
        }
        total = total
            .checked_add(metadata.len())
            .ok_or_else(|| frontend("Quellgrenze überschritten."))?;
        if total > MAX_SOURCE_BYTES || sources.len() >= MAX_SOURCES {
            return Err(frontend("Quellgrenze überschritten."));
        }
        let mut source = String::new();
        std::fs::File::open(&path)
            .map_err(|e| CompileError::Io(e.to_string()))?
            .take(metadata.len() + 1)
            .read_to_string(&mut source)
            .map_err(|e| CompileError::Io(e.to_string()))?;
        if source.len() as u64 != metadata.len() {
            return Err(frontend("Quelle änderte sich."));
        }
        if source.contains('@') {
            return Err(frontend(
                "Templates und eingebettete Eingaben werden nicht unterstützt.",
            ));
        }
        let tokens = lex(&source, &path.to_string_lossy())
            .map_err(|e| CompileError::Frontend(e.render(&source)))?;
        if tokens.iter().any(|token| {
            matches!(
                &token.kind,
                TokenKind::RawForeignBlock { .. }
                    | TokenKind::Embed(_)
                    | TokenKind::Extern
                    | TokenKind::Format(..)
            ) || matches!(&token.kind, TokenKind::Ident(n) if n == "templ")
        }) {
            return Err(frontend(
                "Nur gewöhnliche lokale Phos-Quellen ohne Fremdcode oder Templates.",
            ));
        }
        let program = crate::parser::parse(tokens, &path.to_string_lossy())
            .map_err(|e| CompileError::Frontend(e.render(&source)))?;
        sources.push((path, source, program));
    }
    if !sources.iter().any(|(path, _, _)| path == entry)
        || !sources
            .iter()
            .all(|(_, _, program)| plain_program(program, &names))
    {
        return Err(frontend("Nur flache lokale Module ohne externe Imports."));
    }
    Ok(sources
        .into_iter()
        .map(|(path, source, _)| (path, source))
        .collect())
}

pub(super) struct AssemblyEmission {
    pub(super) module: String,
    components: Vec<String>,
    file: PathBuf,
    result: RefCell<Option<String>>,
}

impl AssemblyEmission {
    fn select(
        manifest: &PackageManifest,
        modules: &[ParsedModule],
        requested: &str,
        profile: &str,
        scratch: &Path,
        root: &Path,
    ) -> Result<Self, CompileError> {
        let (module, function) = requested
            .split_once("::")
            .ok_or_else(|| frontend("Erwartet --fn MODUL::FUNKTION."))?;
        if !ordinary_ident(module)
            || !ordinary_ident(function)
            || function == "main"
            || manifest.root_dir != root
        {
            return Err(frontend("Nur gewöhnliche lokale freie Funktionen."));
        }
        let mut identities = HashSet::new();
        for m in modules {
            let path = Path::new(&m.hl_display);
            if path.parent() != Some(root)
                || path.file_stem().and_then(|x| x.to_str()) != Some(&m.name)
                || !ordinary_ident(&m.name)
                || !identities.insert(&m.name)
                || !m.std_deps.is_empty()
            {
                return Err(frontend("Nicht eindeutiger oder nicht lokaler Quellgraph."));
            }
        }
        let selected = modules
            .iter()
            .find(|m| m.name == module)
            .ok_or_else(|| frontend("Modul nicht im aktiven Quellgraphen."))?;
        let mut found = selected.program.items.iter().filter_map(|item| match item {
            Item::Fn(f) if f.name == function && f.receiver.is_none() => Some(f),
            _ => None,
        });
        let f = found
            .next()
            .ok_or_else(|| frontend("Freie Funktion nicht im aktiven Quellgraphen."))?;
        if found.next().is_some() || f.foreign.is_some() || !f.generics.is_empty() {
            return Err(frontend(
                "Mehrdeutige oder nicht gewöhnliche freie Funktion.",
            ));
        }
        let mut components = if profile == "prod" {
            let mut names = vec![sanitize_ident(&manifest.name)];
            if !selected.is_entry {
                names.push(
                    ResolvedTarget::Local(selected.name.clone())
                        .hmod_ident()
                        .ok_or_else(|| frontend("Modulname nicht eindeutig."))?,
                );
            }
            names
        } else {
            vec![selected.name.clone()]
        };
        components.push(function.to_owned());
        Ok(Self {
            module: module.to_owned(),
            components,
            file: scratch.join("view.s"),
            result: RefCell::new(None),
        })
    }

    pub(super) fn configure(&self, cmd: &mut Command, artifact: &Path) -> Result<(), CompileError> {
        let artifact = artifact
            .to_str()
            .filter(|p| !p.contains(','))
            .ok_or_else(|| frontend("Rust-Ausgabepfad nicht darstellbar."))?;
        let file = self
            .file
            .to_str()
            .filter(|p| !p.contains(','))
            .ok_or_else(|| frontend("Asm-Ausgabepfad nicht darstellbar."))?;
        cmd.arg(format!("--emit=link={artifact},asm={file}"));
        Ok(())
    }

    // ThinLTO may ignore the explicit asm filename and emit several codegen
    // units next to the exact linked artifact; all remain inside scratch.
    pub(super) fn capture(&self, artifact: &Path) -> Result<(), CompileError> {
        let mut files = Vec::new();
        if self.file.is_file() {
            files.push(self.file.clone());
        }
        let parent = artifact
            .parent()
            .ok_or_else(|| frontend("Asm-Ausgabe nicht eindeutig."))?;
        let prefix = format!(
            "{}.",
            artifact
                .file_name()
                .and_then(|p| p.to_str())
                .ok_or_else(|| frontend("Asm-Ausgabe nicht eindeutig."))?
        );
        for item in std::fs::read_dir(parent).map_err(|e| CompileError::Io(e.to_string()))? {
            let item = item.map_err(|e| CompileError::Io(e.to_string()))?;
            if item
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".rcgu.s"))
            {
                files.push(item.path());
            }
        }
        if files.len() > MAX_ASSEMBLY_FILES {
            return Err(frontend("Zu viele Assemblerdateien."));
        }
        let mut bytes = 0_u64;
        let mut selected = None;
        for file in files {
            let meta =
                std::fs::symlink_metadata(&file).map_err(|e| CompileError::Io(e.to_string()))?;
            if !meta.is_file() {
                return Err(frontend("Asm-Ausgabe nicht regulär."));
            }
            bytes = bytes
                .checked_add(meta.len())
                .ok_or_else(|| frontend("Asm-Ausgabe zu groß."))?;
            if bytes > MAX_ASSEMBLY_BYTES {
                return Err(frontend("Asm-Ausgabe zu groß."));
            }
            let mut source = String::new();
            std::fs::File::open(&file)
                .map_err(|e| CompileError::Io(e.to_string()))?
                .take(meta.len() + 1)
                .read_to_string(&mut source)
                .map_err(|e| CompileError::Io(e.to_string()))?;
            if source.len() as u64 != meta.len() {
                return Err(frontend("Asm-Ausgabe änderte sich."));
            }
            if let Some(extent) = extract(&source, &self.components)?
                && selected.replace(extent).is_some()
            {
                return Err(frontend("Mehrdeutiges Assembler-Symbol."));
            }
        }
        let selected = selected.ok_or_else(|| frontend("Kein vollständiges passendes Symbol; eventuell optimiert oder nicht unterstütztes Rust-Symbolformat."))?;
        *self.result.borrow_mut() = Some(selected);
        Ok(())
    }
}

fn identifier<'a>(input: &mut &'a str) -> Option<&'a str> {
    let count = input.bytes().take_while(u8::is_ascii_digit).count();
    let len = input.get(..count)?.parse::<usize>().ok()?;
    if len == 0 {
        return None;
    }
    *input = input.get(count..)?;
    if input.starts_with('_') {
        *input = input.get(1..)?;
    }
    let name = input.get(..len)?;
    if !name.is_ascii() {
        return None;
    }
    *input = input.get(len..)?;
    Some(name)
}

// Match only direct Rust v0 function paths, never a substring, shim,
// generic instance, suffix, or speculative demangling.
fn symbol_matches(symbol: &str, parts: &[String]) -> bool {
    let Some(mut input) = symbol.strip_prefix("_RNv") else {
        return false;
    };
    if parts.len() == 3 {
        let Some(rest) = input.strip_prefix("Nt") else {
            return false;
        };
        input = rest;
    } else if parts.len() != 2 {
        return false;
    }
    let Some(rest) = input.strip_prefix('C') else {
        return false;
    };
    input = rest;
    if let Some(disambiguator) = input.strip_prefix('s') {
        let Some((hash, rest)) = disambiguator.split_once('_') else {
            return false;
        };
        if !hash.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
        input = rest;
    }
    parts
        .iter()
        .all(|part| identifier(&mut input) == Some(part.as_str()))
        && input.is_empty()
}

fn extract(source: &str, parts: &[String]) -> Result<Option<String>, CompileError> {
    let mut symbol = None;
    let mut body = Vec::new();
    let mut complete = None;
    let mut types = HashSet::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(decl) = trimmed
            .strip_prefix(".type")
            .and_then(|s| s.trim().split_once(','))
            && decl.1.trim() == "@function"
            && symbol_matches(decl.0.trim(), parts)
            && !types.insert(decl.0.trim())
        {
            return Err(frontend("Mehrdeutige Assembler-Typdeklaration."));
        }
        if let Some(label) = trimmed.strip_suffix(':') {
            if symbol_matches(label, parts) {
                if symbol.is_some() || complete.is_some() || !types.contains(label) {
                    return Err(frontend(
                        "Mehrdeutiges oder unvollständiges Assembler-Symbol.",
                    ));
                }
                symbol = Some(label);
            } else if symbol.is_some() && !label.starts_with(".L") {
                return Err(frontend("Assembler-Symbol ohne eindeutiges Ende."));
            }
        }
        if let Some(active) = symbol {
            body.push(line);
            if let Some(size) = trimmed.strip_prefix(".size") {
                let (name, extent) = size
                    .trim()
                    .split_once(',')
                    .ok_or_else(|| frontend("Assembler-Größe nicht eindeutig."))?;
                let end = extent
                    .trim()
                    .strip_suffix(active)
                    .and_then(|s| s.strip_suffix('-'))
                    .ok_or_else(|| frontend("Assembler-Größe nicht eindeutig."))?;
                if name.trim() != active
                    || !end.strip_prefix(".Lfunc_end").is_some_and(|suffix| {
                        !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                    })
                    || body
                        .iter()
                        .rev()
                        .nth(1)
                        .is_none_or(|line| line.trim().strip_suffix(':') != Some(end))
                    || body
                        .iter()
                        .filter(|line| line.trim().strip_suffix(':') == Some(end))
                        .count()
                        != 1
                {
                    return Err(frontend("Assembler-Größe nicht eindeutig."));
                }
                complete = Some(body.join("\n") + "\n");
                symbol = None;
                body.clear();
            }
        }
    }
    if symbol.is_some() {
        return Err(frontend("Assembler-Symbol ohne eindeutiges Ende."));
    }
    Ok(complete)
}

impl Driver {
    pub fn assembly_view(
        target: &Path,
        explicit_file: bool,
        profile: Option<&str>,
        requested: &str,
    ) -> Result<String, CompileError> {
        let local = LocalTarget::resolve(target, explicit_file)?;
        let ctx = BuildContext::for_host(
            profile
                .or(local.manifest.default_profile.as_deref())
                .unwrap_or("dev"),
        );
        if !matches!(ctx.profile.as_str(), "dev" | "prod") {
            return Err(frontend(
                "Nur dev oder prod mit den üblichen nativen Profilvorgaben.",
            ));
        }
        let inputs = screen(&local.entry, &local.root)?;
        host(&ctx)?;
        let scratch = Scratch::new()?;
        let driver =
            Driver::with_cache_dir(scratch.0.join("cache"))?.with_default_prod_lto(NativeLto::Thin);
        let t0 = Instant::now();
        let (manifest, modules) =
            driver.load_module_graph_with_policy(&local.entry, &ctx, false, true, true)?;
        local.verify(&manifest, &modules, &inputs)?;
        let request = AssemblyEmission::select(
            &manifest,
            &modules,
            requested,
            &ctx.profile,
            &scratch.0,
            &local.root,
        )?;
        let _artifact =
            driver.compile_loaded(manifest, modules, &ctx, false, t0, Some(&request))?;
        request
            .result
            .into_inner()
            .ok_or_else(|| frontend("Keine passende Assembler-Ausgabe."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_assembly_symbols_and_extents_are_exact() {
        let parts = ["demo".to_owned(), "value".to_owned()];
        let valid = "_RNvCs4abc_4demo5value";
        assert!(symbol_matches(valid, &parts));
        assert!(symbol_matches(
            "_RNvNtCs4abc_4demo5inner5value",
            &["demo".into(), "inner".into(), "value".into()]
        ));
        assert!(symbol_matches(
            "_RNvNtCs4abc_4demo18___hmod_local_alpha5value",
            &["demo".into(), "__hmod_local_alpha".into(), "value".into()]
        ));
        for bad in [
            "_RNvCs4abc_4demo5value.llvm.1",
            "_RNvCs4abc_5other5value",
            "_RNvCs4abc_4demo6values",
            "_RNvCs4abc_4demo5valueX",
            "_RINvCs4abc_4demo5valueE",
        ] {
            assert!(!symbol_matches(bad, &parts), "{bad}");
        }
        let complete = format!(
            "\t.type\t{valid},@function\n{valid}:\n\tretq\n.Lfunc_end0:\n\t.size\t{valid}, .Lfunc_end0-{valid}\n"
        );
        let result = extract(&complete, &parts).unwrap().unwrap();
        assert!(
            result.starts_with(&format!("{valid}:\n")) && result.ends_with(&format!("-{valid}\n"))
        );
        assert!(extract("", &parts).unwrap().is_none());
        assert!(extract(&complete.replace(".size", ".other"), &parts).is_err());
        assert!(extract(&complete.replace(".Lfunc_end0:", ".Lwrong:"), &parts).is_err());
        assert!(
            extract(
                &complete.replace(".Lfunc_end0:\n", ".Lfunc_end0:\n\tretq\n"),
                &parts
            )
            .is_err()
        );
        assert!(extract(&complete.replace("@function", "@object"), &parts).is_err());
        assert!(extract(&format!("{complete}{complete}"), &parts).is_err());
        let unrelated = complete.replace("4demo", "5other");
        assert_eq!(
            extract(&format!("{unrelated}{complete}"), &parts)
                .unwrap()
                .unwrap(),
            result
        );
    }
}
