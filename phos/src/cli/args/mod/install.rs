use super::super::target::Target;
use phos::cache::resolve_cache_dir;
use phos::comptime::BuildContext;
use phos::driver::{CompileError, Driver};

pub const SKILL: &str = "phos mod install <paket@current|quelle#paket[@version]> [-p profil]
paket@current verwendet den lokalen Workspace. quelle#paket@current wählt
einmalig den Commit des Standardbranches.
Baut ein externes Programm und installiert es in PHOS_BIN, standardmäßig unter PHOS_HOME/bin.
Verwende nur vertrauenswürdige Quellen.";

pub fn run(args: &[String]) -> Result<(), CompileError> {
    let target = Target::parse("install", args)?;
    let cache = resolve_cache_dir().map_err(|e| CompileError::Io(e.to_string()))?;
    let (name, graph) = phos::packages::external(&cache, &target.path.to_string_lossy())
        .map_err(|e| CompileError::Frontend(format!("Fehler: {e}\n")))?;
    let ctx = BuildContext::for_host(target.profile.or(graph.profile()).unwrap_or("dev"));
    let entry = graph.entry().to_owned();
    let dest = phos::dotphos::bin()
        .map_err(|e| CompileError::Io(e.to_string()))?
        .join(name);
    Driver::with_cache_dir(cache)?.leased_executable(&entry, Some(graph), &ctx, Some(&dest))?;
    println!("{}", dest.display());
    Ok(())
}
