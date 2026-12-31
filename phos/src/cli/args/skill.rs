use super::api;
use crate::cli::commands::{COMMANDS, group_skill};

pub const SKILL: &str = "phos skill [thema ... | --list]
Lies die Phos-Sprachhilfe oder die Anleitung für einen Befehl.
Ohne Thema erscheint der Einstieg für Menschen und Coding-Agenten.
Mit --list siehst du alle Themen. Probiere phos skill types all oder phos skill mod get.
Für die API eines bereits verfügbaren Moduls nutze phos api docs.";

const TOPICS: &[(&str, &str)] = &[
    ("types", include_str!("skill/static/types/index.md")),
    ("types all", include_str!("skill/static/types/all.md")),
    ("types one", include_str!("skill/static/types/one.md")),
    (
        "types generics",
        include_str!("skill/static/types/generics.md"),
    ),
    ("api contracts", include_str!("skill/static/contracts.md")),
    ("modules", include_str!("skill/static/modules.md")),
    ("packages", include_str!("skill/static/packages.md")),
];

pub fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        print!("{}", include_str!("skill/static/index.md"));
        return Ok(());
    }
    if args == ["--list"] {
        for (name, _) in TOPICS {
            println!("{name}");
        }
        for cmd in COMMANDS {
            println!("{}", cmd.name);
        }
        for topic in [
            "mod",
            "cache",
            "editor",
            "toolchain",
            "api",
            "api docs",
            "api search",
            "api diff",
        ] {
            println!("{topic}");
        }
        return Ok(());
    }
    let topic = args.join(" ").replace(':', " ");
    let topic = match topic.as_str() {
        "contracts" => "api contracts",
        other => other,
    };
    if let Some((_, text)) = TOPICS.iter().find(|(name, _)| *name == topic) {
        print!("{text}");
        return Ok(());
    }
    if args[0] == "api" {
        println!("{}", api::skill(&args[1..])?);
        return Ok(());
    }
    if matches!(topic, "mod" | "cache" | "editor" | "toolchain") {
        print!("{}", group_skill(topic));
        return Ok(());
    }
    if let Some(cmd) = COMMANDS.iter().find(|cmd| cmd.name == topic) {
        println!("{}", cmd.skill);
    } else {
        return Err(format!(
            "Unbekanntes Thema {topic:?}. Themen mit phos skill --list anzeigen."
        ));
    }
    Ok(())
}
