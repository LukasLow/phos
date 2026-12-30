use super::build::report;
use phos::driver::{CompileError, Driver};
use phos::manifest::valid_name;
use std::path::Path;

pub const SKILL: &str = r##"phos prod [ziel]

Baut die konfigurierten Produktionsziele aus phos.toml nach .dist/.
phos prod verwendet alle Ziele, phos prod meinproj nur den Abschnitt
[prod.meinproj]. Der folgende Manifestabschnitt gehört zum Einstieg main.phos.

    [prod.meinproj]
    main = "./main.phos"

Für einen einmaligen Build mit frei gewähltem Ausgabepfad nutze stattdessen
phos build ./main.phos -p prod -o ./programm."##;

pub fn run(args: &[String]) -> Result<(), CompileError> {
    if args.len() > 1 || !args.iter().all(|s| valid_name(s)) {
        return Err(CompileError::Frontend(format!("{SKILL}\n")));
    }
    let driver = Driver::new()?;
    for (artifact, stats) in driver.production(Path::new("."), args.first().map(String::as_str))? {
        report(&artifact, stats);
    }
    Ok(())
}
