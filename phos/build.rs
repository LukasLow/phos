#[path = "build/version.rs"]
mod version;

#[path = "src/cli/args/editor/vsix.rs"]
mod vsix;

#[path = "src/lib/stdlib/files.rs"]
mod stdlib_files;

fn main() {
    version::configure();
    println!(
        "cargo:rustc-env=PHOS_COMPILED_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    vsix::build(&out);
    println!("cargo:rerun-if-env-changed=PHOS_BUNDLE_DIR");
    let root = std::env::var_os("PHOS_BUNDLE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "../stdlib".into());
    let files = if root.try_exists().expect("Stdlib-Pfad prüfen") {
        println!("cargo:rerun-if-changed={}", root.display());
        stdlib_files::files(&root).expect("Stdlib einbetten")
    } else {
        Vec::new()
    };
    std::fs::write(out.join("stdlib.rs"), format!("&{files:?}")).unwrap();
}
