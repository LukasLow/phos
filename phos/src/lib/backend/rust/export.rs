//! Export a local, dependency-free Phos library as a source-only Cargo package.
use super::*;
use std::io::Write;

#[path = "export_inventory.rs"]
mod inventory;
#[path = "export_portability.rs"]
mod portability;

const RUNTIME_SOURCE: &str = include_str!("runtime.rs");
const LICENSE: &str = include_str!("runtime-license.txt");

fn error(message: impl std::fmt::Display) -> CompileError {
    CompileError::Frontend(format!("phos rustify: {message}\n"))
}

fn write_new(path: &Path, contents: &str) -> std::io::Result<()> {
    fs::File::create_new(path)?.write_all(contents.as_bytes())
}

struct ValidationScratch(PathBuf);

impl ValidationScratch {
    fn new(cache_dir: &Path) -> Result<Self, CompileError> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(error)?
            .as_nanos();
        let path = cache_dir.join(format!(".rustify-check-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).map_err(error)?;
        Ok(Self(path))
    }

    fn source_path(&self) -> PathBuf {
        self.0.join("bundle.rs")
    }

    fn metadata_path(&self) -> PathBuf {
        self.0.join("bundle.rmeta")
    }

    fn validate(
        &self,
        name: &str,
        source: &str,
        smap: &SourceMap,
        std: &LoadedStd,
    ) -> Result<(), CompileError> {
        let rs_path = self.source_path();
        write_new(&rs_path, source).map_err(error)?;
        let mut cmd = Command::new("rustc");
        cmd.args([
            "-Coverflow-checks=yes",
            "--edition=2024",
            "--error-format=json",
            "--crate-name",
            name,
            "--crate-type=lib",
            "--emit=metadata",
            "-Copt-level=3",
            "-Cdebuginfo=0",
        ]);
        add_std_extern_flags(&mut cmd, std, &[]);
        cmd.arg("-o").arg(self.metadata_path()).arg(rs_path);
        let output = cmd
            .output()
            .map_err(|e| CompileError::Io(format!("`rustc` Aufruf fehlgeschlagen: {e}")))?;
        if !output.status.success() {
            let raw_stderr = String::from_utf8_lossy(&output.stderr).to_string();
            let diagnostics = map_rustc_stderr(&raw_stderr, smap);
            return Err(CompileError::Backend {
                diagnostics,
                raw_stderr,
            });
        }
        Ok(())
    }
}

impl Drop for ValidationScratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.source_path());
        let _ = fs::remove_file(self.metadata_path());
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn publish_root_manifest(dest: &Path, contents: &str) -> std::io::Result<()> {
    // Publish a fully written file without replacing an existing entry. A
    // same-directory hard link provides exclusive publication on supported
    // filesystems. No crash durability or concurrent mutation guarantee.
    let staged = dest.join(".Cargo.toml.pending");
    let mut file = fs::File::create_new(&staged)?;
    let result = (|| {
        file.write_all(contents.as_bytes())?;
        drop(file);
        std::fs::hard_link(&staged, dest.join("Cargo.toml"))
    })();
    let _ = fs::remove_file(&staged);
    result
}

fn write_export(
    dest: &Path,
    name: &str,
    source: &str,
    inventory: &str,
    artifacts: &[(PathBuf, String)],
) -> std::io::Result<()> {
    write_export_with(dest, name, source, inventory, artifacts, write_new)
}

fn write_export_with(
    dest: &Path,
    name: &str,
    source: &str,
    inventory: &str,
    artifacts: &[(PathBuf, String)],
    write: impl Fn(&Path, &str) -> std::io::Result<()>,
) -> std::io::Result<()> {
    // Never replace an existing directory, file, or symbolic link.
    fs::create_dir(dest)?;
    fs::create_dir(dest.join("src"))?;
    fs::create_dir(dest.join("deps"))?;
    let runtime = dest.join("deps/phos_runtime");
    fs::create_dir(&runtime)?;
    fs::create_dir(runtime.join("src"))?;
    write(&dest.join("src/lib.rs"), source)?;
    write(
        &runtime.join("Cargo.toml"),
        "[package]\nname = \"phos_runtime\"\nversion = \"0.0.0\"\nedition = \"2024\"\nlicense = \"MPL-2.0\"\npublish = false\n",
    )?;
    write(&runtime.join("src/lib.rs"), RUNTIME_SOURCE)?;
    write(&runtime.join("LICENSE"), LICENSE)?;
    write(&dest.join("PHOS-LICENSE"), LICENSE)?;
    for (relative, text) in artifacts {
        let path = dest.join(relative);
        fs::create_dir_all(path.parent().expect("artifact parent"))?;
        write(&path, text)?;
    }
    write(&dest.join("phos-export.json"), inventory)?;
    write(
        &dest.join("README.md"),
        "# Phos Rust source export\n\nExperimental local Cargo package, generated for the host prod profile. This is not a stable Rust API and is not publishable on crates.io. The included Phos runtime is covered by MPL-2.0 (see PHOS-LICENSE and deps/phos_runtime/LICENSE); source-packages contains the external source modules and selected local license/notice texts when present. Source licensing and permission to redistribute remain the author's responsibility; this export does not relicense code. Existing fatal runtime checks can terminate the entire Rust host process. Build with Cargo offline, only use trusted source. The phos-export.json inventory records source package identities, inline modules, resolved imports and the runtime dependency. Its fingerprints are not authentication.\n",
    )?;
    // Only the last operation creates the root Cargo manifest. Earlier write
    // failures may leave an incomplete directory but no usable root manifest.
    publish_root_manifest(
        dest,
        &format!(
            "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[workspace]\n\n[dependencies]\nphos_runtime = {{ path = \"deps/phos_runtime\" }}\n"
        ),
    )
}

/// Preserve each actually used external package's source and explicitly
/// selected local license/notice material, separately from the runtime.
fn external_artifacts(
    graph: &packages::Graph,
    modules: &[ParsedModule],
    allowed: Option<&Path>,
) -> Result<Vec<(PathBuf, String)>, CompileError> {
    let mut artifacts = Vec::new();
    let mut packages = std::collections::BTreeSet::new();
    for module in modules {
        let path = Path::new(&module.hl_display);
        let owner = graph
            .export_owner(path)
            .ok_or_else(|| error("Export-Paket fehlt."))?;
        if owner.prefix.is_empty() {
            continue;
        }
        let base = PathBuf::from("source-packages").join(&owner.prefix);
        let relative = inventory::relative_source(path, &owner.manifest.root_dir)?;
        artifacts.push((base.join("source").join(relative), module.hl_source.clone()));
        if packages.insert(owner.prefix.clone()) {
            let root = allowed.ok_or_else(|| error("Lokale Bibliothekswurzel fehlt."))?;
            let package_license = owner.manifest.root_dir.join("LICENSE");
            let license_root = match fs::symlink_metadata(&package_license) {
                Ok(_) => owner.manifest.root_dir.as_path(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => root,
                Err(e) => return Err(error(e)),
            };
            let license =
                crate::templ::read_export_text(&license_root.join("LICENSE"), license_root)
                    .map_err(|e| {
                        error(format!(
                            "Export-Paket {} benötigt lokale LICENSE: {e}",
                            owner.manifest.name
                        ))
                    })?;
            if license.trim().is_empty() {
                return Err(error("Leere Export-Paketlizenz."));
            }
            artifacts.push((base.join("LICENSE"), license));
            let package_root = owner.manifest.root_dir.as_path();
            for (notice_root, scope) in [(root, "library-root"), (package_root, "package")] {
                // The selected library root can now be the package root;
                // the same notices belong to the export only once.
                if scope == "package" && notice_root == root {
                    continue;
                }
                for file in ["NOTICE", "NOTICE.txt", "COPYRIGHT"] {
                    let path = notice_root.join(file);
                    match fs::symlink_metadata(&path) {
                        Ok(_) => {
                            let text = crate::templ::read_export_text(&path, notice_root)
                                .map_err(error)?;
                            artifacts.push((base.join(scope).join(file), text));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                        Err(e) => return Err(error(e)),
                    }
                }
            }
        }
    }
    artifacts.sort_by(|left, right| left.0.cmp(&right.0));
    if artifacts.windows(2).any(|p| p[0].0 == p[1].0) {
        return Err(error("Mehrdeutige Export-Quelldateien."));
    }
    Ok(artifacts)
}

/// Read only a regular project manifest in the already selected directory.
/// Unlike general compilation, export never follows a manifest symlink.
fn export_manifest_at(dir: &Path) -> Result<Option<PackageManifest>, CompileError> {
    let candidate = dir.join("phos.toml");
    let metadata = match fs::symlink_metadata(&candidate) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(error(format!("Manifest: {e}"))),
    };
    if metadata.is_symlink() || !metadata.is_file() {
        return Err(error(
            "Das Export-Manifest muss eine reguläre Datei ohne Symlink sein.",
        ));
    }
    let canonical = crate::templ::require_export_source(&candidate, dir).map_err(error)?;
    if canonical.parent() != Some(dir) {
        return Err(error(
            "Das Export-Manifest muss im ausgewählten Projektordner liegen.",
        ));
    }
    let text = crate::templ::read_export_text(&canonical, dir).map_err(error)?;
    crate::manifest::parse_manifest_text(&canonical, &text)
        .map(Some)
        .map_err(CompileError::Frontend)
}

fn discover_export_manifest(target: &Path) -> Result<PackageManifest, CompileError> {
    let start = if target.is_dir() {
        target
    } else {
        target
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    };
    let start = start.canonicalize().map_err(error)?;
    for dir in start.ancestors() {
        if let Some(manifest) = export_manifest_at(dir)? {
            return Ok(manifest);
        }
    }
    Err(error("Keine phos.toml im ausgewählten Projekt gefunden."))
}

impl Driver {
    /// Export a host Prod library and the compiler's runtime source. Only an
    /// ordinary local project with internal modules is supported at this stage.
    pub fn rustify(self, target: &Path, dest: &Path) -> Result<(), CompileError> {
        self.rustify_with_local_libraries(target, dest, None)
    }

    pub fn rustify_with_local_libraries(
        mut self,
        target: &Path,
        dest: &Path,
        allowed: Option<&Path>,
    ) -> Result<(), CompileError> {
        match fs::symlink_metadata(dest) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(error(format!("Ausgabeordner: {e}"))),
            Ok(_) => return Err(error("Ausgabeordner existiert bereits.")),
        }
        // Preserve the project selected by the original spelling. A named
        // module is resolved canonically by the normal build helper; discovering
        // its manifest afterwards could accidentally select a different project.
        let manifest = if crate::source::is_source(target) || target == Path::new(".") {
            discover_export_manifest(target)?
        } else {
            let cwd = std::env::current_dir()
                .and_then(|path| path.canonicalize())
                .map_err(error)?;
            export_manifest_at(&cwd)?
                .ok_or_else(|| error("Keine phos.toml im aktuellen Projektordner gefunden."))?
        };
        let path = module_target::resolve_with_export_manifest(target, "build", Some(&manifest))?;
        let path = crate::templ::require_export_source(&path, &manifest.root_dir).map_err(error)?;
        let name = format!("phos_export_{}", manifest.name.replace('-', "_"));
        if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(error(
                "Cargo-Paketname benötigt ASCII-Buchstaben, Ziffern oder Unterstriche.",
            ));
        }
        let root = manifest.root_dir.clone();
        // Construct a local graph without resolving named project dependencies,
        // fetching anything, or exporting dependencies from another package.
        let allowed = allowed
            .map(|path| path.canonicalize())
            .transpose()
            .map_err(error)?;
        if allowed.as_ref().is_some_and(|path| !path.is_dir()) {
            return Err(error("Lokale Bibliothekswurzel muss ein Verzeichnis sein."));
        }
        self.external =
            Some(packages::local_export_graph(manifest, allowed.as_deref()).map_err(error)?);
        let ctx = BuildContext::prod();
        let (_, mut modules) = self.load_module_graph_with_source_policy(
            &path,
            &ctx,
            false,
            true,
            false,
            Some(&root),
        )?;
        let graph = self.external.as_ref().expect("export graph");
        for module in &modules {
            if graph.export_owner(Path::new(&module.hl_display)).is_none() {
                return Err(error(
                    "Nur Module unterhalb des Projekts werden unterstützt.",
                ));
            }
            if !module.std_deps.is_empty() {
                return Err(error(
                    "Externe Stdlib-Module werden beim Export noch nicht unterstützt.",
                ));
            }
            if module
                .program
                .items
                .iter()
                .any(|item| matches!(item, Item::Fn(f) if f.foreign.is_some()))
            {
                return Err(error(
                    "Native Funktionen in Projektmodulen werden noch nicht unterstützt.",
                ));
            }
        }
        if modules
            .last()
            .expect("entry module")
            .program
            .items
            .iter()
            .any(|item| matches!(item, Item::Fn(f) if f.name == "main" && f.receiver.is_none()))
        {
            return Err(error("Bibliothek ohne def main() erwartet."));
        }
        let mut cache = Session::start(&self.cache_dir, false)?;
        let std = self.load_required_std(&modules, &ctx, &mut cache)?;
        let apis = build_all_apis(&mut modules, &std)?;
        let scratch = ValidationScratch::new(&self.cache_dir)?;
        let (source, smap, c) = build_prod_bundle(
            &modules,
            &apis,
            true,
            &scratch.source_path().display().to_string(),
        )?;
        if !c.is_empty() || !c.static_archives.is_empty() || !c.dynamic_libs.is_empty() {
            return Err(error("C-Interop/Linking wird noch nicht unterstützt."));
        }
        portability::portable(&source)?;
        // Validate the actual generated Rust as a library before publishing.
        scratch.validate(&name, &source, &smap, &std)?;
        // Leave incomplete new output visible on I/O failure; never recursively
        // delete a directory whose ownership might have changed.
        let inventory = inventory::render(
            &name,
            graph,
            &modules,
            &ctx,
            self.rustc_version(),
            &source,
            RUNTIME_SOURCE,
        )?;
        let artifacts = external_artifacts(graph, &modules, allowed.as_deref())?;
        write_export(dest, &name, &source, &inventory, &artifacts)
            .map_err(|e| error(format!("Ausgabe: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("phos-export-{tag}-{}-{nonce}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rustify_manifest_last_on_earlier_write_failure() {
        let temp = Temp::new("write-failure");
        let dest = temp.0.join("exported");
        for failed in ["phos-export.json", "README.md"] {
            let dest = dest.join(failed);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            let result =
                write_export_with(&dest, "export", "// fixture", "{}", &[], |path, text| {
                    if path == dest.join(failed) {
                        return Err(std::io::Error::other("synthetic write failure"));
                    }
                    write_new(path, text)
                });
            assert!(result.is_err());
            assert!(!dest.join("Cargo.toml").exists());
            assert!(!dest.join(".Cargo.toml.pending").exists());
            assert_eq!(
                fs::read_to_string(dest.join("src/lib.rs")).unwrap(),
                "// fixture"
            );
            assert!(dest.join("deps/phos_runtime/Cargo.toml").is_file());
        }
    }

    #[test]
    fn rustify_manifest_publication_never_replaces_existing_file() {
        let temp = Temp::new("publish-failure");
        let final_path = temp.0.join("Cargo.toml");
        let staged = temp.0.join(".Cargo.toml.pending");
        write_new(&final_path, "sentinel").unwrap();
        assert!(publish_root_manifest(&temp.0, "replacement").is_err());
        assert_eq!(fs::read_to_string(&final_path).unwrap(), "sentinel");
        assert!(!staged.exists());
        write_new(&staged, "other sentinel").unwrap();
        assert!(publish_root_manifest(&temp.0, "replacement").is_err());
        assert_eq!(fs::read_to_string(&staged).unwrap(), "other sentinel");
        assert_eq!(fs::read_to_string(&final_path).unwrap(), "sentinel");
    }
}
