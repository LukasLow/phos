# Arbeit an Phos

## Leitbild und Module

Phos orientiert sich bei der Syntax an Python, bei der CLI und der Einfachheit
an Go und beim Sicherheitsmodell an Rust.

- Eine Datei ist ein Modul. Der Einstieg eines Ordnermoduls heißt `__init__.phos`.
  Der Wechsel von `http.phos` zu `http/__init__.phos` erhält den Importpfad
  und die öffentliche API. Das gilt auch direkt unter `stdlib/` und bei
  mehrteiligen Pfaden. Relative Importe in der verschobenen Datei beziehen
  sich auf ihren neuen Ordner. Beide Formen gleichzeitig sind mehrdeutig.
- Dateien im selben Ordner werden nie automatisch zusammengeführt.
  Nur eigene Definitionen und explizite Reexporte gehören zum Ordnermodul.
  Ein Ordner ohne `__init__.phos` stellt selbst keine API bereit.
- Direkte Importe aus `_internal/` sind in jedem Phos-Paket auf den
  übergeordneten Ordner und dessen Unterordner beschränkt.
- Lege interne Implementierungen neuer Stdlib-Module unter `_internal/` ab.
  Der Einstieg exportiert die gewünschten Namen explizit, zum Beispiel
  mit `from ._internal:insert include insert` in `stdlib/bit/__init__.phos`.
- Sichere diese Regeln bei Änderungen an der Modulauflösung mit Regressionstests ab.

## Code und Tests

- Verwende für den Compiler und die Phos-Stdlib keine externen Rust-Crates.
  Nutze für Rust-Code ausschließlich die Rust-Standardbibliothek.
- Nenne den Rust-Moduleinstieg eines Ordners `_rust.rs` statt `mod.rs`.
  So bleiben Rust-Module und Phos-Module klar unterscheidbar. Binde den
  Einstieg im übergeordneten Rust-Modul mit `#[path = "ordner/_rust.rs"]`
  ein. Für die Bibliothekswurzel legt `Cargo.toml` den Pfad fest.
  Fachdateien behalten ihre Namen. Für Phos gilt weiterhin `__init__.phos`.
- Gib jeder Datei eine klar abgegrenzte Aufgabe und benenne sie danach.
  Vermeide Sammeldateien wie `utils.rs`.
- Lege Entwicklerwerkzeuge, Vergleichsprogramme und Messhilfen unter `.dev/` ab, lokale Ergebnisse unter `.dev/results/`.
- Registriere jede neue Rust-Integrationstestdatei in
  [phos/tests/suite.rs](phos/tests/suite.rs). In [phos/Cargo.toml](phos/Cargo.toml)
  ist die automatische Testsuche mit `autotests = false` deaktiviert.

## Arbeitsweise

- Lies die einschlägigen Kapitel der [Sprachspezifikation](.spec/00-overview.md).
  Die [Stdlib-Planung](.spec/stdlib/README.md) ist ein veränderbarer Entwurf.
- Prüfe vor einer Stdlib-Aufnahme mit `python3 currentque.py` die drei aktiven
  Plätze. Nur LukasLow vergibt das Label `stdlib:admission`. Öffne pro Modul
  einen PR mit vollständigem Modulpfad im Titel.
- Stimme jeden neuen Ordner und jede neue Datei unter `stdlib/` vor dem
  Anlegen mit Lukas ab. Kandidaten werden zunächst in `phos_libs` entwickelt.
  Prüfe die öffentliche API, Fehlerfälle, abhängige Module und beide Profile.
  Halte die Ergebnisse im PR fest.
- Öffne neue PRs als Draft (`gh pr create --draft`). Wähle **Ready for review**
  (`gh pr ready`), sobald die Änderung geprüft ist und Lukas über den Merge
  entscheiden kann. Bei weiterer Arbeit setze den PR zurück auf Draft.
- Jeder PR soll einen eigenen [Changelog-Eintrag](CONTRIBUTING.md#changelog)
  unter `.changes/unreleased/` enthalten. Erstelle ihn im Repo-Root mit
  `nix develop -c changie new`, beschreibe die Änderung kurz auf Englisch
  und committe die erzeugte YAML-Datei im selben PR.
- Merge PRs immer mit **Squash and merge** (`gh pr merge --squash`).
- Öffne vor jedem Merge mit `code-show pr <Nummer>` den vollständigen
  PR-Diff in VS Code und warte auf das ausdrückliche Okay von Lukas.
  Ändert sich der PR danach, zeige den aktuellen Diff erneut und hole
  vor dem Merge die Freigabe für diesen Stand ein.
- Die Sprachhilfe liegt unter `phos/src/cli/args/skill/static/`. Befehlshilfe
  gehört zum jeweiligen `SKILL`. API-Dokumentation steht im Phos-Quelltext.
- Führe in `phos/` gezielt `cargo soft -- FILTER` aus. Bei Compileränderungen
  vor dem Abschluss auch `cargo slow`, `cargo fmt --all -- --check` und
  `cargo clippy --all-targets -- -D warnings` ausführen.
- Prüfe den Diff und stage nur ausdrücklich gewählte Dateien oder Ordner.
  Die lokalen Archive `.old/` und `.oldone/` bleiben außerhalb von Git.
