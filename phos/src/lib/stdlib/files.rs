use std::{fs, io, path::Path};

/// Stable relative paths for embedding and exact cache verification.
pub fn files(root: &Path) -> io::Result<Vec<(String, String)>> {
    snapshot(root, true)
}

pub fn snapshot(root: &Path, skip_plans: bool) -> io::Result<Vec<(String, String)>> {
    fn visit(
        dir: &Path,
        prefix: &str,
        result: &mut Vec<(String, String)>,
        skip_plans: bool,
    ) -> io::Result<()> {
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::Error::other(format!(
                "Kein regulärer Ordner: {}",
                dir.display()
            )));
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            // Local quality fixtures can contain binaries and symlinks. Never
            // traverse them or include them in the embedded source identity.
            if skip_plans && entry.file_name() == ".dev" {
                continue;
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| io::Error::other("Ungültiger Dateiname"))?;
            let path = format!("{prefix}{name}");
            let kind = entry.file_type()?;
            if kind.is_dir() {
                visit(&entry.path(), &format!("{path}/"), result, skip_plans)?;
            } else if kind.is_file() {
                if skip_plans && name == "TODO.md" {
                    continue;
                }
                result.push((path, fs::read_to_string(entry.path())?));
            } else {
                return Err(io::Error::other(format!("Unzulässige Datei: {path}")));
            }
        }
        Ok(())
    }
    let mut result = Vec::new();
    visit(root, "", &mut result, skip_plans)?;
    result.sort_unstable();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dev_benchmarks_never_enter_the_stdlib_bundle() {
        let root = std::env::temp_dir().join(format!("phos-stdlib-files-{}", std::process::id()));
        let http = root.join("web/http");
        fs::create_dir_all(http.join(".dev/nested")).unwrap();
        fs::write(http.join("__init__.phos"), "example").unwrap();
        fs::write(http.join(".dev/nested/fixture"), [0xff]).unwrap();
        fs::write(http.join(".dev/bench.phos"), "not a module").unwrap();
        let data = files(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            data,
            vec![("web/http/__init__.phos".into(), "example".into())]
        );
    }
}
