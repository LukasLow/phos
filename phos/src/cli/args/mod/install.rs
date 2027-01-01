use super::super::target::Target;
use phos::cache::resolve_cache_dir;
use phos::comptime::BuildContext;
use phos::driver::{CompileError, Driver};

pub const SKILL: &str = "phos mod install <quelle[@version]> [--bin modul] [-p profil]
quelle@current wählt einmalig den Commit des Standardbranches.
--bin cmd:server wählt cmd/server.phos oder cmd/server/__init__.phos.
Als Quelle verwendet . das lokale Projekt. Jedes Programm braucht def main().
Baut das gewählte Programm und installiert es in PHOS_BIN, standardmäßig unter PHOS_HOME/bin.
Der letzte Modulname wird zum Dateinamen, hier server.
phos mod install example.org/team/tools@1.2.3 --bin cmd:server
phos mod install example.org/team/tools@1.2.3 --bin cmd:client
Verwende nur vertrauenswürdige Quellen.";

pub fn run(args: &[String]) -> Result<(), CompileError> {
    let target = Target::parse("install", args)?;
    let cache = resolve_cache_dir().map_err(|e| CompileError::Io(e.to_string()))?;
    let (name, graph) = phos::packages::program(&cache, &target.path.to_string_lossy(), target.bin)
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
