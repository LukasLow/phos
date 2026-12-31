use super::super::target::Target;
use phos::driver::{CompileError, graph};

pub const SKILL: &str = r##"phos mod graph [datei.phos|projekt[/modul]] [--reverse] [--depth N] [--json] [-p profil]

Welche Module lädt mein Programm? Ohne Ziel beginnt der Baum bei main.phos,
ersatzweise __init__.phos. Der Projektname in phos.toml erlaubt auch ein Ziel
wie meinproj/main. Mit -p prod siehst du die aktiven Importe dieses Profils.
Ohne -p gilt default_profile aus dem Manifest oder dev.

    phos mod graph ./main.phos --depth 2 --json
    phos mod graph meinproj/model --reverse -p prod

Jede Nummer bezeichnet ein Modul. Ein ↩ verweist auf eine bereits ausgegebene
Nummer, auch bei Zyklen. --depth N folgt bis zu N Kanten ab dem Ziel.
Vorwärts liest der Compiler die Quellen an der Tiefengrenze nicht mehr.
--reverse zeigt, wer das Ziel importiert. Dafür liest Phos auch bei begrenzter
Ausgabetiefe die Projektquellen, überspringt aber versteckte Unterordner,
Symlinks und eingebettete Projekte mit eigenem Manifest.

Der Graph wertet Abhängigkeiten offline aus. Ein zitierter Alias verweist
auf den Eintrag im jeweiligen phos.toml. Für Git-Pakete nutzt Phos phos.lock
und vendor/phos/ oder den lokalen Cache. Fehlende Git-Quellen erscheinen als
unresolved. Die Abfrage lädt keine Pakete nach.

--json liefert root, reverse, profile, nodes und edges. Knoten enthalten id,
kind, path, origin und depth. Kanten enthalten from, to in Suchrichtung und
den ursprünglichen Importpfad import. Die IDs gelten innerhalb einer Ausgabe."##;

pub fn run(args: &[String]) -> Result<(), CompileError> {
    let target = Target::parse("graph", args)?;
    let ctx = target.context("graph")?;
    print!(
        "{}",
        graph::render(target.path, &ctx, target.reverse, target.depth, target.json)?
    );
    Ok(())
}
