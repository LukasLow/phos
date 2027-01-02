//! Compile and cache the Rust support required by generated programs.
use crate::{cache::hash_hex, driver::CompileError, timings::fs};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

#[derive(Debug, Clone)]
pub struct BuiltRuntime {
    pub rlib_path: PathBuf,
    pub hash: String,
    pub cached: bool,
    pub build_ms: u128,
}

pub(crate) fn library_flags(ctx: &crate::comptime::BuildContext) -> Vec<&'static str> {
    let optimization = if ctx.profile == "prod" {
        "-Copt-level=3"
    } else {
        "-Copt-level=0"
    };
    let mut flags = vec![optimization, "-Coverflow-checks=yes"];
    if ctx.lto == Some(crate::comptime::NativeLto::Thin) {
        // ThinLTO may consume LLVM bitcode from these native rlibs.
        // The flag list is already hashed into each library cache key.
        flags.push("-Cembed-bitcode=yes");
    }
    flags
}

pub fn runtime_for_context(
    cache_dir: &Path,
    rustc_version: &str,
    ctx: &crate::comptime::BuildContext,
) -> Result<BuiltRuntime, CompileError> {
    let flags = library_flags(ctx);
    let runtime_src = concat!(
        include_str!("runtime.rs"),
        "\nmod unsigned {\n",
        include_str!("unsigned.rs"),
        "\n}",
        "\nmod binary_arithmetic {\n",
        include_str!("binary_arithmetic.rs"),
        "\n}",
        "\nmod binary_format {\n",
        include_str!("binary_format.rs"),
        "\n}",
        "\nmod fixed_float {\n",
        include_str!("fixed_float.rs"),
        "\n}",
        "\nmod fraction {\n",
        include_str!("fraction.rs"),
        "\n}",
        "\nmod rational {\n",
        include_str!("rational.rs"),
        "\n}",
        "\nmod integer_words {\n",
        include_str!("integer_words.rs"),
        "\n}",
        "\nmod bigint {\n",
        include_str!("bigint.rs"),
        "\n}",
    );

    let hash = hash_hex(&[
        crate::version::CACHE_ID.as_bytes(),
        rustc_version.as_bytes(),
        runtime_src.as_bytes(),
        flags.join(" ").as_bytes(),
    ]);
    let out_dir = cache_dir.join("std").join("runtime");
    fs::create_dir_all(&out_dir).map_err(|e| CompileError::Io(e.to_string()))?;

    let rlib_path = out_dir.join(format!("libphos_runtime-{hash}.rlib"));
    if crate::timings::measure("cache-validation", || rlib_path.exists()) {
        crate::timings::cache_event("runtime", "phos_runtime", "hit", "matching-key-rlib");
        return Ok(BuiltRuntime {
            rlib_path,
            hash,
            cached: true,
            build_ms: 0,
        });
    }

    crate::timings::miss(
        "runtime",
        "phos_runtime",
        &rlib_path,
        "libphos_runtime-",
        ".rlib",
        "matching-key-rlib-missing",
    );
    let start = Instant::now();
    let src_path = out_dir.join(format!("phos_runtime-{hash}.rs"));
    fs::write(&src_path, runtime_src).map_err(|e| CompileError::Io(e.to_string()))?;

    let mut cmd = Command::new("rustc");
    cmd.arg("--edition=2024")
        .arg("--crate-type=rlib")
        .arg("--crate-name=phos_runtime")
        .args(flags)
        .arg("-C")
        .arg("debuginfo=0")
        .arg("-o")
        .arg(&rlib_path)
        .arg(&src_path);
    let output = crate::timings::rustc_output(&mut cmd, false)
        .map_err(|e| CompileError::Io(format!("Konnte `rustc` nicht starten: {e}")))?;

    if !output.status.success() {
        return Err(CompileError::Io(format!(
            "Interner Fehler beim Bauen von phos_runtime:\n{}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }

    Ok(BuiltRuntime {
        rlib_path,
        hash,
        cached: false,
        build_ms: start.elapsed().as_millis(),
    })
}
