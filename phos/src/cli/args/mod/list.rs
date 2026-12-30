pub const SKILL: &str = "phos mod list
Listet die direkten Abhängigkeiten aus dem aktuellen Projektmanifest auf.";

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err(SKILL.into());
    }
    for dep in phos::packages::list()? {
        println!("{dep}");
    }
    Ok(())
}
