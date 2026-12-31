pub const SKILL: &str = "phos feedback

Feedback ist willkommen!

Compiler, CLI und Werkzeuge:
  https://github.com/LukasLow/phos/issues

Bibliotheken:
  https://github.com/LukasLow/phos_libs/issues

Erstelle gerne ein Issue mit deiner Frage, Fehlermeldung oder Idee.
Sicherheitsprobleme bitte privat melden.";

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err(SKILL.into());
    }
    println!("{SKILL}");
    Ok(())
}
