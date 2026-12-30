use super::{BuildContext, BuildStats, CompileError, Driver, artifact_output, discover_manifest};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
impl Driver {
    pub fn production(
        &self,
        dir: &Path,
        selected: Option<&str>,
    ) -> Result<Vec<(PathBuf, BuildStats)>, CompileError> {
        let manifest = discover_manifest(dir).map_err(CompileError::Frontend)?;
        let mut jobs = Vec::new();
        let mut outputs = HashSet::new();
        for (name, target) in &manifest.prod {
            if selected.is_some_and(|s| s != name) {
                continue;
            }
            let error =
                |msg: &str| CompileError::Frontend(format!("Fehler [prod.{name}]: {msg}\n"));
            let main = target
                .main
                .as_deref()
                .ok_or_else(|| error("Pflichtfeld `main` fehlt."))?;
            if Path::new(main).is_absolute() || !crate::source::is_source(Path::new(main)) {
                return Err(error("`main` muss eine relative .phos-Datei sein."));
            }
            let source = manifest.root_dir.join(main);
            if !source.is_file()
                || discover_manifest(&source.canonicalize().map_err(|e| error(&e.to_string()))?)
                    .map_err(CompileError::Frontend)?
                    .manifest_path
                    != manifest.manifest_path
            {
                return Err(error(&format!(
                    "Keine Quelldatei `{main}` im Projekt gefunden."
                )));
            }
            let path = target
                .output
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| Path::new(".dist").join(name));
            if path.is_absolute() {
                return Err(error("`output` muss relativ zum Manifest sein."));
            }
            let dest = manifest.root_dir.join(path);
            if !outputs.insert(artifact_output::prepare(&dest)?) {
                return Err(error("Mehrere Ziele haben dieselbe Ausgabe."));
            }
            jobs.push((source, dest));
        }
        if jobs.is_empty() {
            return Err(CompileError::Frontend(match selected {
                Some(name) => format!("Fehler: Unbekanntes Produktionsziel `{name}`.\n"),
                None => "Fehler: Keine [prod.<Zielname>]-Einträge in phos.toml.\n".into(),
            }));
        }
        let mut built = Vec::new();
        for (source, dest) in jobs {
            let (artifact, stats) = self.compile_target(&source, &BuildContext::prod(), true)?;
            built.push((artifact, dest, stats));
        }
        built
            .into_iter()
            .map(|(artifact, dest, stats)| {
                artifact_output::publish(artifact.path(), &dest)?;
                Ok((dest, stats))
            })
            .collect()
    }
}
