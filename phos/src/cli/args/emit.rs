use super::target::Target;
use phos::driver::{CompileError, Driver};

pub const SKILL: &str = "phos emit <.|ordner|datei.phos|--file PFAD> [-p profil]
Mit --file PFAD liest Phos die angegebene Datei unabhängig von ihrer Endung.
Importierte Module behalten die Endung .phos.
Gibt den erzeugten Rust-Quelltext des Projekts auf stdout aus.";

pub fn run(args: &[String]) -> Result<(), CompileError> {
    let target = Target::parse("emit", args)?;
    let ctx = target.context("emit")?;
    print!(
        "{}",
        Driver::new()?
            .with_file_target(target.file)
            .emit_rust_with_context(target.path, &ctx)?
    );
    Ok(())
}
