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

## Verbindliche Entwurfsregeln

Phos orientiert sich bei der Syntax an Python, bei der CLI und der Einfachheit
an Go und beim Sicherheitsmodell an Rust. Der Sprachkern bleibt klein.
Webserver, Fenster und Spiele sollen dieselben Sprachmittel verwenden.
Die dafür nötigen APIs gehören in Bibliotheken.

### Drei Ebenen

| Ebene | Typische Sprachmittel |
| --- | --- |
| Anwendungen schreiben | Funktionen, `type … all` und `one`, `where`, `match`, Fehler und nebenläufige Aufgaben |
| Bibliotheken entwickeln | Zusätzlich nach Bedarf Generics, `type Name contract:`, Bitmasken mit `any` und Templates mit `templ` und `@` |
| Systemnah arbeiten | Speicherverwaltung, native Schnittstellen mit `def!rs`, `def!c` und `extern` sowie plattformspezifische Optimierungen |

Jede Ebene soll sich nutzen lassen, ohne die nächste beherrschen zu müssen.
Der Maßstab für eine Bibliotheks-API ist ein gewöhnlicher Anwendungsfall.
Wer einen Webdienst schreibt, soll weder die Lebensdauer interner Puffer
verwalten noch routinemäßig zwischen `!take` und `!copy` wählen müssen.
Bibliotheksautoren behalten die Kontrolle über [Besitz und Ausleihen](02-ownership.md).
Wo eine Operation Besitz überträgt oder eine Kopie erfordert, muss die API
die Kosten und Folgen erkennbar machen.

### Sicherheit und Fehler

Phos soll Sicherheitsbedingungen möglichst beim Übersetzen nachweisen.
Ein gültiger Nachweis soll eine erneute Prüfung zur Laufzeit ersparen.
Fehlt der Nachweis, muss das Programm die Voraussetzung sichtbar prüfen
oder eine Operation mit explizitem Fehlerfall verwenden. Ein fehlgeschlagener
Zugriff darf nie unbemerkt einen erfundenen Wert liefern.

```phos
def lookup(items List[Int], index Int) -> Int?:
    if index in 0..len(items):
        return items[index]
    return None

def main():
    items := [10, 20]
    print(lookup(items, 1))
    print(lookup(items, 2))
```

Die Ausgabe lautet `Some(20)` und dann `None`. Die Bedingung weist die
[Indexgrenzen](06-data-types.md) für genau diese Liste nach. Ohne sie lehnt
Phos den Zugriff auf `items[index]` ab. Beim zweiten Aufruf fehlt das Element.
Dafür genügt ein [optionaler Wert](04-optionals.md). Muss der Aufrufer auch
die Ursache kennen, liefert die Funktion ein [`Result`](03-errors.md).
Fehler werden behandelt oder ausdrücklich weitergereicht.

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
| `-> Int \|\| Str` | `return` liefert eine Zahl, `fail` einen Fehlertext |
| `aufruf()?`, `aufruf() \|\| 0` | Weitergabe und Ersatzwert |
| `!read`, `!mut`, `!take`, `!copy` | Zugriffsmodi |
| `@embed("daten.txt")` | Datei beim Übersetzen einbetten |

## Wo steht welche Information?

Diese Kapitel erklären die Regeln der Sprache. `phos skill` bietet
einen Einstieg ohne Internetzugriff. `phos skill --list` zeigt alle
verfügbaren Themen. Für die Bedienung eines Befehls lesen `phos skill mod get`
und `phos mod get --help` denselben Hilfetext.

Der [Stdlib-Index](stdlib/README.md) ordnet die geplanten Module ihren
Libs zu und beschreibt die Aufnahme neuer Module.

Die Dokumentation einer konkreten API steht direkt in der Quelldatei.
Im [API-Beispiel](../examples/api) zeigt `phos api docs .main:double`
die Zusage zu `double`. `phos api search double` durchsucht den verfügbaren
Bestand. `phos mod list` zeigt dagegen die direkten Abhängigkeiten des Projekts.

## Langfristige Ziele und offene Fragen

Die folgenden Ziele geben die Richtung vor. Die jeweiligen Fachkapitel
beschreiben, welche Teile heute verfügbar sind.

- **Compiler.** Phos soll sich selbst übersetzen können. Ein eigenes Backend
  soll sich anhand derselben Programme mit dem heutigen [Rust-Backend](13-backends-tooling.md)
  vergleichen lassen.
- **Bibliotheken.** Für Web und Netzwerk sollen geprüfte Eingaben, eigene
  Typen für SQL und HTML sowie gemeinsame Fristen und Abbruchsignale den
  sicheren Weg vereinfachen. Für Spiele und Fenster sollen typisierte IDs
  auf Objekte in einem Pool verweisen. Ein Zugriff muss erkennen lassen,
  wenn das Objekt bereits entfernt wurde.
- **Effekte.** Der Compiler soll aus Aufrufen ableiten können, welche Datei-
  und Netzwerkzugriffe ein Programm benötigt. Heute dokumentiert
  [`permission`](15-api.md) die vorgesehenen Zugriffe. Die Laufzeit erzwingt diese Angaben nicht.
- **Nebenläufigkeit.** [Actors und Supervisoren](14-cluster.md) sollen Zustand
  isolieren und nach Fehlern einen Neustart ermöglichen. Für die heutigen
  [Aufgaben](07-concurrency.md) bleibt zu klären, wie ein Abbruch beim
  impliziten Warten mit teilweise abgeschlossenen Ein- und Ausgaben zusammenwirkt.
- **Numerik.** SIMD und GPU-Kernel sollen für rechenintensive Aufgaben
  verfügbar werden. Der Compiler soll prüfen, welche Sprachmittel das
  jeweilige Ziel unterstützt.

Zwei Fragen betreffen die Grenzen der Typprüfung. Wie bleibt eine
[`where`-Bedingung](05-types.md) bei Änderungen über `!mut` garantiert?
Wie unterscheiden wir [Größen](10-units.md) mit gleicher physikalischer
Dimension, aber verschiedener Bedeutung wie Gray und Sievert?
