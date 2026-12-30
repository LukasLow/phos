use crate::timings::fs;
use std::path::{Path, PathBuf};

pub use crate::dotphos::cache as resolve_cache_dir;

/// Deterministic 64-bit FNV-1a hash as 16-char lowercase hex string (zero dependencies).
pub fn hash_hex(parts: &[&[u8]]) -> String {
    let _timing = crate::timings::span("hashing");
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in *part {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

pub fn sanitize_namespace(ns: &str) -> String {
    ns.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn ensure_package_layout(cache_root: &Path, namespace: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(cache_root.join("std"))?;
    let pkg_root = cache_root
        .join("caches")
        .join(sanitize_namespace(namespace));
    fs::create_dir_all(pkg_root.join("dev").join("bin"))?;
    fs::create_dir_all(pkg_root.join("prod"))?;
    Ok(pkg_root)
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Ok(meta) = entry.metadata() {
                if meta.is_dir() {
                    total += dir_size_bytes(&p);
                } else if meta.is_file() {
                    total += meta.len();
                }
            }
        }
    }
    total
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}
