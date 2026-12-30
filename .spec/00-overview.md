# Phos — Sprachspezifikation

Eine Phos-Quelldatei endet auf `.phos`. Ein eingerückter Block gehört
zur vorangehenden Zeile mit Doppelpunkt. Verwende vier Leerzeichen pro
Ebene. Ein Programm beginnt in einer eigenen parameterlosen Funktion
`main`.

```phos
def double(value Int) -> Int:
    return value * 2

def main():
    answer := double(21)
    print(answer)
```

Speichere das Beispiel als `main.phos`. `phos check main.phos` prüft die
Datei. `phos run main.phos` gibt `42` aus. Ein eigenes Projekt mit
Manifest lässt sich mit `phos init demo` anlegen.

## Kapitel

| Kapitel | Thema |
| --- | --- |
| [01](01-bindings.md) | Namen, Bindungen und Zuweisungen |
| [02](02-ownership.md) | Besitz, Ausleihen und Übergabe |
| [03](03-errors.md) | Fehler, Resultate und Weitergabe |
| [04](04-optionals.md) | Optionale Werte |
| [05](05-types.md) | Typen, Varianten, Methoden und Generics |
| [06](06-data-types.md) | Daten, Ausdrücke und Kontrollfluss |
| [07](07-concurrency.md) | Nebenläufige Aufgaben |
| [08](08-macros.md) | Templates und eingebettete Dateien |
| [09](09-modules-stdlib.md) | Module, Pakete, Manifest und Stdlib-Namensräume |
| [10](10-units.md) | Einheiten und Dimensionen |
| [12](12-interop.md) | Rust- und C-Interop |
| [13](13-backends-tooling.md) | Compiler, Profile und Werkzeuge |
| [14](14-cluster.md) | Entwurf für verteilte Programme |
| [15](15-api.md) | API-Verträge, Dokumentation und Tests |
| [16](16-object-blocks.md) | Objektblöcke |

Die Kapitelnummern bleiben für bestehende Verweise erhalten. Kapitel 11
war im Vorgänger nicht belegt. Ausdrücklich als Entwurf gekennzeichnete
Abschnitte gehören noch nicht zum Sprachumfang.

## Zeichen im Überblick

| Schreibweise | Bedeutung |
| --- | --- |
| `name := wert` und `name = wert` | Bindung anlegen und vorhandene Bindung ändern |
| `name Int` und `-> Int` | Typangabe und Rückgabetyp |
| `modul:name` | Name aus einem gebundenen Modul |
| `wert.feld`, `Typ.Variante` | Feld, Methode oder Typmitglied |
| `Int?` | Optionaler Wert |
| `aufruf()?`, `aufruf() \|\| 0` | Weitergabe und Ersatzwert |
| `!read`, `!mut`, `!take`, `!copy` | Zugriffsmodi |
| `@embed("daten.txt")` | Datei beim Übersetzen einbetten |

## Wo steht welche Information?

Diese Kapitel erklären die Regeln der Sprache. `phos skill` bietet
einen Einstieg ohne Internetzugriff. `phos skill --list` zeigt alle
verfügbaren Themen. Für die Bedienung eines Befehls lesen `phos skill mod get`
und `phos mod get --help` denselben Hilfetext.

Der [Stdlib-Index](stdlib/README.md) ordnet die geplanten Module ihren
Libs zu und verweist auf die [Queue für neue Module](../QUEUE.md).

Die Dokumentation einer konkreten API steht direkt in der Quelldatei.
Im [API-Beispiel](../examples/api) zeigt `phos api docs .main:double`
die Zusage zu `double`. `phos api search double` durchsucht den verfügbaren
Bestand. `phos mod list` zeigt dagegen die direkten Abhängigkeiten des Projekts.
