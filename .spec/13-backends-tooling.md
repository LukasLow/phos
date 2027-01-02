# 13 — Compiler, Profile und Werkzeuge

## Vom Quelltext zum Programm

Der Phos-Compiler ist in Rust geschrieben. Cargo baut die CLI. Für ein
Phos-Programm erzeugt die CLI Rust-Code und ruft `rustc` direkt auf. Das
Programm braucht dafür kein eigenes Cargo-Projekt. Die Rust-Laufzeit von
Phos gehört zum Backend. Sie steht auch ohne externe Stdlib zur Verfügung.

Die folgenden Aufgaben können sich beim Laden weiterer Module wiederholen.

1. Quellen finden, lokale Templates laden und expandieren. Beim Lexen und
   Parsen entstehen die strukturierten Sprachknoten mit Quellpositionen.
2. Aktive `comptime`-Zweige wählen und den Importgraphen aufbauen. Die
   Abhängigkeiten eines Moduls bestimmen, welche Namen und Typen es sieht.
3. Deklarationen, Typen, Einheiten, API-Verträge und Besitzregeln prüfen.
   Der Compiler unterscheidet Zugriffe auf Werte von Modulzugriffen.
4. Rust erzeugen. Das Backend übersetzt eingebetteten C-Code bei Bedarf
   über den C-Compiler und den Archivierer. Der Rust-Compiler übernimmt
   weitere Prüfungen und die native Codeerzeugung. Diagnosen werden, soweit
   möglich, auf Positionen der Phos-Quellen zurückgeführt.

Die [Compilersteuerung](../phos/src/lib/compiler/pipeline.rs) verbindet die
Schritte. Die Verzeichnisse im Compiler gliedern Zuständigkeiten.
Sie definieren keine öffentliche, versionierte IR-Schnittstelle.

## Prüfungen und Artefakte

`phos check` prüft das Ziel ohne abschließendes Linken eines Programms.
`phos emit` zeigt den erzeugten Rust-Code. `phos build` baut ein Programm
für ein Ziel mit eigenem `main`, sonst eine Bibliothek. Mit `-o` lässt sich
das Artefakt an einen gewünschten Pfad ausgeben. `phos run` baut und startet
das ausdrücklich gewählte Programm. Nach `--` folgen dessen Argumente.

Im Entwicklungsprofil lassen sich Bibliotheken einzelner Module
wiederverwenden. Für `prod` fasst das Backend lokale Module in einer
Rust-Übersetzungseinheit zusammen und optimiert den erzeugten Code.
Lokale Programmziele von `build` und `run` nutzen in `prod` standardmäßig
ThinLTO. `--lto off` schaltet es für den jeweiligen Aufruf aus.

Der Compiler berechnet für Funktionen getrennte Fingerprints für Signatur
und Körper. Marker im Cache zeigen, welche Teile sich geändert haben. Die kleinste
wiederverwendbare Rust-Bibliothek im Dev-Build umfasst ein Modul.

Vom Einstieg aus folgt der Compiler den aktiven Importen. Erst nach der
Template-Expansion stehen die verwendeten Module fest. Für die Berechnung
der Fingerprints kann er je Modul eine Aufgabe einplanen. Bei einem großen
Einzelmodul kann er Gruppen von Deklarationen verteilen.

Im Prod-Profil kann der Compiler auch die Rust-Codegenerierung auf die
verwendeten Module verteilen, sobald deren Typen und APIs feststehen.
Er setzt den Rust-Code, die C-Anteile und die Zuordnung zu Phos-Quellzeilen
in der bisherigen Modulreihenfolge zusammen. Für das fertige Bundle bleibt
es bei einem Aufruf von `rustc` zur Übersetzung.

Die verfügbare CPU-Parallelität und die Zahl der Aufgaben begrenzen die
Zahl der Threads. Gleichzeitige Aufträge im selben Prozess teilen sich die
Hilfsthreads. Während des Starts prüft der Scheduler, ob noch Arbeit
für weitere Threads ansteht. Freie Threads übernehmen Aufgaben anderer
Threads. Kleine Eingaben verarbeitet der Aufrufer selbst. Die Ergebnisse
fließen in Quellreihenfolge in den Modulschlüssel ein. Mit `--timings`
laufen beide Schritte seriell, damit die Messung auf dem aufrufenden
Thread alle Phasen erfasst.

## Explizite Zielauswahl

Die native CLI baut und prüft gegenwärtig ausschließlich für ihren eigenen
Host. Die explizite Zielauswahl bei `build` und `check` akzeptiert ein
`--target TRIPLE` aus der untenstehenden Matrix oder einzelne, eindeutige
OS-, CPU- und ABI-Flags. Die Zielauswahl ändert das Profil nicht.

| Auswahl | Ziel |
| --- | --- |
| `--linux` | `{arch}-unknown-linux-gnu`, mit `--musl` stattdessen musl |
| `--darwin`, `--macos` | `{arch}-apple-darwin` |
| `--windows` | `{arch}-pc-windows-msvc` |
| `--amd64`, `--x86_64` | `x86_64` |
| `--arm64`, `--aarch64` | `aarch64` |
| `--wasm` | `wasm32-wasip1` (WASI Preview 1) |
| `--target wasm32-unknown-unknown` | Freistehendes WASM |

Native OS-Flags übernehmen ohne CPU-Auswahl die Host-CPU. Ein einzelnes
CPU-Flag erhält Host-OS und Host-ABI. `--musl` ist nur für Linux zulässig.
`--target` ist exklusiv mit den anderen Selektoren; doppelte und
widersprüchliche Selektoren sind Fehler. `--wasm` ist nicht mit nativer CPU
oder ABI kombinierbar.

Ein gewähltes Ziel muss sowohl dem Triple der Phos-CLI als auch dem
tatsächlichen `rustc`-Host entsprechen; die Rust-std-Komponente muss vorliegen.
Nur dann nutzt der Compiler den vorhandenen nativen Backendpfad und dieselben
Cache-Schlüssel wie ohne Zielauswahl. Andere native Ziele, ABI-Wechsel und
beide WASM-Ziele sind noch nicht unterstützt: Die CLI weist sie vor
Projektauflösung, Cache- oder Ausgabeschreibzugriffen ab, ohne auf den Host
zurückzufallen. Es wird kein WASM-Artefakt erzeugt. Ohne Selektoren bleibt
das bisherige Host-Verhalten unverändert.

`phos build --list-targets` und `phos check --list-targets` zeigen die zehn
vorgesehenen Triples, Aliase, Host und lokal auffindbare Rust-std-Dateien.
Die Übersicht prüft nicht die tatsächliche Verfügbarkeit von SDK oder Linker
und startet keine Installation von Zielkomponenten. Sie ist ohne Projekt
verwendbar. `run`, `test`, `emit` und weitere Befehle akzeptieren keine
Zielselektoren.

## Profile und bedingte Kompilierung

Die explizite Wahl mit `-p` hat Vorrang vor `default_profile` im Manifest.
Fehlt beides, gilt `dev`. Weitere Profilnamen wie `staging` stehen dem
Programm zur Verfügung. Der Name `prod` wählt den optimierten Build.

```phos
import build

def main():
    comptime if build:profile == "dev":
        print("Entwicklung")
    else:
        print(build:profile)
```

`build:OS` und `build:ARCH` beschreiben die Zielplattform. Ein bedingter
Import auf Modulebene zieht nur im gewählten Zweig eine Abhängigkeit nach
sich. Das [Profilbeispiel](../examples/comptime_profile/main.phos) zeigt
eine Auswahl unterschiedlicher Implementierungen.

Produktionsziele stehen im Manifest. `phos prod` baut alle Einträge,
`phos prod app` wählt das folgende Ziel.

```toml
[prod.app]
main = "./main.phos"
output = "./.dist/app"
```

## Verzeichnisse und Wiederverwendung

`PHOS_HOME` legt das Stammverzeichnis fest. Der Standard ist `~/.phos`.
Der Compiler legt die wiederverwendbaren Artefakte in `cache/` ab.
Installierte Programme liegen in `bin/`, falls `PHOS_BIN` keinen anderen
Ort vorgibt. Das Projektverzeichnis allein ändert diese Vorgaben nicht.

Der Compiler erfasst Signaturen und Implementierungen getrennt.
Ein geänderter Funktionskörper kann einen neuen Build des Moduls erfordern,
obwohl sich seine öffentliche Schnittstelle nicht ändert. Eine geänderte
Signatur kann auch abhängige Module betreffen. Profil, Werkzeugversion
und verwendete Abhängigkeiten sind bei der Wiederverwendung relevant.
Eine [API-Differenz](15-api.md) und die Entscheidung über die Gültigkeit
eines Build-Artefakts sind unterschiedliche Prüfungen.

`phos cache info` zeigt Pfad und Größe. `phos cache clean 7d` bereinigt
alte verwaltete Artefakte. `--timings` bei `build` und `check` liefert
Messwerte für den Compiler. `phos bench` misst Programmläufe.

## Weitere Entwicklung

Die [Compiler-Roadmap](compiler-roadmap.md) beginnt mit einem eigenständigen
`phos check` für reine Phos-Projekte. Weitere Ziele sind Selbstübersetzung
und ein zweiter Übersetzungsweg. Für den Backendvergleich sind
dieselben Eingaben, Diagnosen, Programmresultate sowie getrennte Messungen
von kalten und warmen Builds relevant. Der aktuelle Compiler bietet keine
Umschaltung auf einen eigenen LLVM- oder Maschinencode-Generator.
