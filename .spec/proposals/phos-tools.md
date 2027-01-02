# Entwurf für `phos tools`

Dieser Entwurf sammelt Diagnosewerkzeuge für die CLI. Die Beispiele zeigen
vorgeschlagene Befehle. Heute zeigt [`phos emit`](../13-backends-tooling.md)
den erzeugten Rust-Code. `phos build --timings` liefert bereits Laufzeiten
und Cacheentscheidungen. Beide Befehle bleiben erhalten.

## Zuerst den erzeugten Maschinencode zeigen

Warum bleibt bei einer Bitoperation eine Schleife im Programm? Dafür ist
der optimierte Aufrufer nach dem Linken interessant. Ein kleines
Vergleichswerkzeug in [PR #71](https://github.com/LukasLow/phos/pull/71)
dient als Prototyp. Die CLI soll zunächst eigenständige Phos-Programme
mit `main` unterstützen.

```sh
phos tools instructions main.phos
phos tools instructions main.phos --symbol main -p prod
phos tools instructions main.phos --all > program.s
phos tools instructions - <<'EOF'
def main():
    word U64 := 1234567
    total U64 := 0
    for _index in 0..10000:
        word = word ^ (word << 13)
        word = word ^ (word >> 7)
        word = word ^ (word << 17)
        total = total ^ word
    print(total)
EOF
```

- Der Standard ist `prod`. Datei, Manifest, Ziel, Importe, Profil und
  Linkeroptionen sollen denselben Buildpfad wie `phos build` benutzen.
  Keine eigenen Optimierungsschalter, die das Messergebnis verfälschen.
- `-` liest den Quelltext von stdin in einem temporären Projekt. Ein
  Here-Dokument wie oben verarbeitet die Shell. Für relative Importe
  zunächst eine echte Datei im Projekt verwenden.
- Das Werkzeug baut das Programm und disassembliert es, ohne es zu
  starten. Wie bei jedem Build müssen die Eingaben vertrauenswürdig sein.
  Temporäre Dateien auch bei Fehlern aufräumen. Vorhandene Ausgaben im
  Projekt dürfen nicht überschrieben werden.
- Standardmäßig den Programmeinstieg anzeigen. `--symbol` und `--all`
  schließen sich aus. Fehlt das Symbol, auf mögliches Inlining und die
  Suche im Aufrufer hinweisen. Bei mehreren Treffern die qualifizierten
  Namen nennen. Ein fehlender Treffer ist ein Fehler.
- Maschinencode auf stdout, Buildmeldungen und Diagnosen auf stderr.
  Bei fehlendem Disassembler die gesuchten Werkzeuge nennen.
  `llvm-objdump` oder ein kompatibles `objdump` wäre nur für diesen
  Befehl erforderlich. Die Nix-Entwicklungsumgebung könnte es mitbringen.

Rust und Go dienen als Referenzen bei der Entwicklung. Für Vergleiche
reicht vorerst das separate Skript. Beim Vergleich müssen Algorithmus,
Überlaufregeln, Eingaben, Ziel und Buildprofil dokumentiert sein.
Die Zahl der Instruktionen allein sagt wenig über die Laufzeit aus.

## Weitere Ideen nach Bedarf

| Vorschlag | Frage, die der Befehl beantworten soll |
| --- | --- |
| `phos tools imports main.phos -p prod` | Über welche aktiven Importe kommt ein Modul ins Programm? |
| `phos tools cache main.phos --why` | Welche Änderung an Datei, Signatur, Funktionskörper oder Profil hat den Neubau ausgelöst? |
| `phos tools expand main.phos` | Was bleibt nach Templates und der Auswahl der aktiven comptime-Zweige übrig? |
| `phos tools size main.phos` | Welche Symbole und Abschnitte belegen den meisten Platz in der Binärdatei? |
| `phos tools checks main.phos` | Welche Index- und Überlaufprüfungen hat der Phos-Compiler bewiesen und welche ans Backend weitergegeben? |

Für `checks` braucht es nachvollziehbare Belege aus dem Compiler. Ob das
Backend später eine Prüfung beseitigt, lässt sich daraus allein nicht
ableiten. Die Vorschläge können unabhängig voneinander bewertet werden.

## Prüfung vor der Umsetzung in der CLI

- Datei und stdin mit demselben kleinen Programm ausprobieren. Ein
  Programm mit beobachtbarer Nebenwirkung in `main` darf beim Inspizieren
  keine solche Wirkung auslösen.
- Dev und Prod, fehlende Werkzeuge, unbekannte Symbole, widersprüchliche
  Optionen und fehlerhafte Quellen abdecken. stdout muss für Umleitungen
  verwendbar bleiben.
- Symbolfilter anhand kleiner Ausgaben für Mach-O und ELF testen.
  Keine exakte Instruktionsfolge für alle CPU- und Compilerversionen
  festschreiben. Ein lokaler Vergleich mit dem regulären Build überprüft,
  ob beide denselben Maschinencode untersuchen.
