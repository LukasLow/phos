use crate::timings::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cache::hash_hex;
use crate::codegen::CUnit;

#[derive(Debug, Clone)]
pub struct CompiledCLib {
    pub cached: bool,
    pub extra_objects: usize,
    pub dir: PathBuf,
    pub lib_name: String,
    pub static_archive_paths: Vec<PathBuf>,
    pub dynamic_libs: Vec<String>,
}

/// Syntax-checks a `CUnit` via `cc -std=c11 -fsyntax-only` (used during `phos check`).
pub fn check_c_unit(
    unit: &CUnit,
    out_dir: &Path,
    stem: &str,
    base_dir: Option<&Path>,
) -> Result<(), String> {
    check_c_unit_with_cache(unit, out_dir, stem, base_dir, None)
}

pub(crate) fn check_c_unit_with_cache(
    unit: &CUnit,
    out_dir: &Path,
    stem: &str,
    base_dir: Option<&Path>,
    cache: Option<&mut crate::cache_gc::Session<'_>>,
) -> Result<(), String> {
    let _timing = crate::timings::span("native-c-check");
    if unit.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let proto_decls = extract_c_prototypes(&unit.c_files, base_dir)?;
    let c_src = unit.render_c_source(&proto_decls);
    let h = hash_hex(&[c_src.as_bytes()]);
    let c_path = out_dir.join(format!("{stem}-{h}.c"));
    if let Some(session) = cache {
        session.write_auxiliary(&c_path, c_src.as_bytes())
    } else {
        fs::write(&c_path, &c_src)
    }
    .map_err(|e| e.to_string())?;

    let mut cmd = Command::new("cc");
    cmd.arg("-std=c11").arg("-fsyntax-only");
    if let Some(bd) = base_dir {
        cmd.arg("-I").arg(bd);
    }
    cmd.arg(&c_path);
    let out = cmd
        .output()
        .map_err(|e| format!("C-Compiler `cc` nicht gefunden: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("C-Fehler in `def!c`:\n{stderr}"));
    }

    // Also syntax-check any referenced `.c` files
    for rel in &unit.c_files {
        let full = resolve_rel(rel, base_dir);
        let mut c2 = Command::new("cc");
        c2.arg("-std=c11").arg("-fsyntax-only");
        if let Some(parent) = full.parent() {
            c2.arg("-I").arg(parent);
        }
        c2.arg(&full);
        let o2 = c2
            .output()
            .map_err(|e| format!("Konnte C-Datei `{}` nicht prüfen: {e}", full.display()))?;
        if !o2.status.success() {
            return Err(format!(
                "C-Fehler in `{}`:\n{}",
                full.display(),
                String::from_utf8_lossy(&o2.stderr)
            ));
        }
    }

    Ok(())
}

/// Compiles a `CUnit` + any `extern "./file.c"` into a cached static library `lib<stem>_c_<hash>.a`.
pub fn compile_c_unit(
    unit: &CUnit,
    out_dir: &Path,
    stem: &str,
    base_dir: Option<&Path>,
) -> Result<Option<CompiledCLib>, String> {
    compile_c_unit_for_package(unit, out_dir, stem, base_dir, stem)
}

// Dev archives use the module name as their stem. Their package names may
// differ even when the normalized cache directory and module name coincide.
pub(crate) fn compile_c_unit_for_package(
    unit: &CUnit,
    out_dir: &Path,
    stem: &str,
    base_dir: Option<&Path>,
    package: &str,
) -> Result<Option<CompiledCLib>, String> {
    let _timing = crate::timings::span("native-c-build");
    if unit.is_empty() {
        return Ok(None);
    }
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;

    let proto_decls = extract_c_prototypes(&unit.c_files, base_dir)?;
    let c_src = unit.render_c_source(&proto_decls);

    let mut hash_inputs = vec![
        crate::version::CACHE_ID.as_bytes().to_vec(),
        // Keep the unsanitized names in the key. Only the filename is normalized.
        package.as_bytes().to_vec(),
        stem.as_bytes().to_vec(),
        c_src.as_bytes().to_vec(),
    ];
    let mut resolved_c_files = Vec::new();
    for rel in &unit.c_files {
        let full = resolve_rel(rel, base_dir);
        let bytes = fs::read(&full).map_err(|e| {
            format!(
                "Konnte `extern \"{rel}\"` ({}) nicht lesen: {e}",
                full.display()
            )
        })?;
        // Relative includes depend on the input directory, even for identical C text.
        hash_inputs.push(full.as_os_str().as_encoded_bytes().to_vec());
        hash_inputs.push(bytes);
        resolved_c_files.push(full);
    }
    let mut static_archive_paths = Vec::new();
    for rel in &unit.static_archives {
        let full = resolve_rel(rel, base_dir);
        if !full.exists() {
            return Err(format!(
                "Statisches Archiv `extern \"{rel}\"` ({}) nicht gefunden.",
                full.display()
            ));
        }
        hash_inputs.push(full.display().to_string().into_bytes());
        static_archive_paths.push(full);
    }
    for dl in &unit.dynamic_libs {
        hash_inputs.push(dl.as_bytes().to_vec());
    }

    let refs: Vec<&[u8]> = hash_inputs.iter().map(|v| v.as_slice()).collect();
    let h = hash_hex(&refs);

    let clean_stem = crate::cache::sanitize_namespace(stem).replace('-', "_");
    let lib_name = format!("{clean_stem}_c_{h}");
    let archive_path = out_dir.join(format!("lib{lib_name}.a"));

    if crate::timings::measure("cache-validation", || archive_path.exists()) {
        crate::timings::cache_event("native-c-archive", stem, "hit", "matching-key-archive");
        return Ok(Some(CompiledCLib {
            cached: true,
            extra_objects: resolved_c_files.len(),
            dir: out_dir.to_path_buf(),
            lib_name,
            static_archive_paths,
            dynamic_libs: unit.dynamic_libs.clone(),
        }));
    }

    if crate::timings::enabled() {
        crate::timings::miss(
            "native-c-archive",
            stem,
            &archive_path,
            &format!("lib{clean_stem}_c_"),
            ".a",
            "matching-key-archive-missing",
        );
    }
    let c_path = out_dir.join(format!("{lib_name}.c"));
    let o_path = out_dir.join(format!("{lib_name}.o"));
    fs::write(&c_path, &c_src).map_err(|e| e.to_string())?;

    let mut cc_cmd = Command::new("cc");
    cc_cmd.arg("-std=c11").arg("-O2").arg("-c");
    if let Some(bd) = base_dir {
        cc_cmd.arg("-I").arg(bd);
    }
    cc_cmd.arg(&c_path).arg("-o").arg(&o_path);
    let out = cc_cmd
        .output()
        .map_err(|e| format!("C-Compiler `cc` nicht gefunden: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("C-Fehler in `def!c`:\n{stderr}"));
    }

    let mut objs = vec![o_path];
    for (idx, extra_c) in resolved_c_files.iter().enumerate() {
        let eo = out_dir.join(format!("{lib_name}_ext{idx}.o"));
        let mut ec = Command::new("cc");
        ec.arg("-std=c11").arg("-O2").arg("-c");
        if let Some(parent) = extra_c.parent() {
            ec.arg("-I").arg(parent);
        }
        ec.arg(extra_c).arg("-o").arg(&eo);
        let eo_out = ec.output().map_err(|e| {
            format!(
                "Konnte C-Datei `{}` nicht kompilieren: {e}",
                extra_c.display()
            )
        })?;
        if !eo_out.status.success() {
            return Err(format!(
                "C-Fehler in `{}`:\n{}",
                extra_c.display(),
                String::from_utf8_lossy(&eo_out.stderr)
            ));
        }
        objs.push(eo);
    }

    let mut ar_cmd = Command::new("ar");
    ar_cmd.arg("rcs").arg(&archive_path);
    for obj in &objs {
        ar_cmd.arg(obj);
    }
    let ar_out = ar_cmd
        .output()
        .map_err(|e| format!("Archivierer `ar` nicht gefunden: {e}"))?;
    if !ar_out.status.success() {
        return Err(format!(
            "`ar` fehlgeschlagen:\n{}",
            String::from_utf8_lossy(&ar_out.stderr)
        ));
    }

    Ok(Some(CompiledCLib {
        cached: false,
        extra_objects: resolved_c_files.len(),
        dir: out_dir.to_path_buf(),
        lib_name,
        static_archive_paths,
        dynamic_libs: unit.dynamic_libs.clone(),
    }))
}

pub fn apply_clib_rustc_flags(cmd: &mut Command, clib: &CompiledCLib) {
    cmd.arg("-L")
        .arg(format!("native={}", clib.dir.display()))
        .arg("-l")
        .arg(format!("static={}", clib.lib_name));
    for arch in &clib.static_archive_paths {
        if let Some(parent) = arch.parent() {
            cmd.arg("-L").arg(format!("native={}", parent.display()));
        }
        if let Some(stem) = arch.file_stem().and_then(|s| s.to_str()) {
            let trimmed = stem.strip_prefix("lib").unwrap_or(stem);
            cmd.arg("-l").arg(format!("static={trimmed}"));
        }
    }
    for dyn_lib in &clib.dynamic_libs {
        cmd.arg("-l").arg(dyn_lib);
    }
}

fn resolve_rel(rel: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(rel);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    match base_dir {
        Some(bd) => bd.join(p),
        None => p.to_path_buf(),
    }
}

/// Extracts top-level non-static C function prototypes from `extern "./file.c"` so single-file
/// `.c` modules work out-of-the-box in strict C11 without requiring a separate `.h` file.
fn extract_c_prototypes(
    c_files: &[String],
    base_dir: Option<&Path>,
) -> Result<Vec<String>, String> {
    let mut protos = Vec::new();
    for rel in c_files {
        let full = resolve_rel(rel, base_dir);
        let text = fs::read_to_string(&full).map_err(|e| {
            format!(
                "Konnte `extern \"{rel}\"` ({}) nicht lesen: {e}",
                full.display()
            )
        })?;
        for line in text.lines() {
            if line.starts_with(' ') || line.starts_with('\t') {
                continue;
            }
            let t = line.trim();
            if t.is_empty()
                || t.starts_with('#')
                || t.starts_with("//")
                || t.starts_with("/*")
                || t.starts_with("static ")
                || t.starts_with("typedef ")
                || t.starts_with("struct ")
                || t.starts_with("enum ")
            {
                continue;
            }
            if let Some(head) = t.strip_suffix('{') {
                let h = head.trim();
                if h.contains('(') && h.ends_with(')') {
                    protos.push(format!("{h};"));
                }
            }
        }
    }
    Ok(protos)
}
