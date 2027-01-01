# 09 — Module, Pakete und Namensräume

## Herkunft eines Imports

Phos entscheidet anhand der Schreibweise, wo es sucht. Die Herkunft
bleibt auch bei fehlenden Dateien eindeutig.

| Import | Ausgangspunkt |
| --- | --- |
| `import .gruss` | Ordner der importierenden Datei |
| `import ..shared:format` | Elternordner innerhalb der Projektwurzel |
| `import "shop":orders` | Projektwurzel, wenn das Manifest den Namen `shop` hat |
| `import "db":client` | Paket mit dem lokalen Alias `db` aus `[deps]` |
| `import bit` | Stdlib-Modul `bit` |
| `import core:compute` | Stdlib-Modul `compute` unter `core` |
| `import build` | Eingebautes Modul für die [Build-Konfiguration](13-backends-tooling.md) |

Nur der Name des Projekts oder der Abhängigkeit steht in doppelten
Anführungszeichen. Ein unbekannter Alias ist ein Fehler. Tragen Projekt
und Abhängigkeit denselben Namen, muss einer der Namen geändert werden.
Ein unzitierter Name fällt nie auf eine gleichnamige Projektdatei zurück.
Das Präfix `std:` ist ungültig.

## Namen binden

Ein Modulimport bindet das letzte Pfadsegment. `as` ersetzt diese Bindung.
`from` importiert einzelne Namen. Ein Einzelimport bindet das Modul selbst
nicht zusätzlich. Für mehrere Module sind Leerzeichen oder ein eingerückter
Block zulässig. Verwende für ein Alias einen einzelnen Import oder den Block.

```phos
import:
    .gruss as greeting
    "shop":orders
from "db":client import connect as open_db
```

Der Doppelpunkt wählt einen Namen aus dem Modul. Der Punkt bezeichnet ein
Feld, eine Methode oder ein Typmitglied. Der führende Punkt eines relativen
Imports gehört zum Pfad. Eine lokale Variable darf so heißen wie ein Modul.

```phos
# gruss.phos
def hallo() -> Str:
    return "Guten Morgen"
```

```phos
# main.phos
import .gruss

def main():
    gruss := ["Ada", "Lin"]
    print(gruss:hallo(), gruss.len())
```

Die Ausgabe ist `Guten Morgen 2`. Der Compiler sucht eine fehlende Methode
nicht nachträglich als Modulfunktion. Bei `palette:Color.Red` stammt der
Typ aus einem Modul. `Red` ist Mitglied des Typs. Dieselbe Unterscheidung
gilt in Mustern, Verträgen und Typangaben. Bindungen in inaktiven
`comptime`-Zweigen stehen nicht zur Verfügung.

## Dateien und Ordner

Eine Quelldatei bildet ein Modul. Für den Import `import .http` sind
`http.phos` und `http/__init__.phos` gleichwertig. Wenn du die Datei in
den Ordner verschiebst und in `__init__.phos` umbenennst, bleiben der
Importpfad und die Aufrufe wie `http:status()` gleich. Existieren beide
Einstiege gleichzeitig, ist der Import mehrdeutig und der Compiler meldet
einen Fehler.

Ein Verzeichnis allein bildet kein Modul. Phos führt die Dateien eines
Ordners niemals automatisch zusammen. Ohne `http/__init__.phos` kannst du
eine vorhandene Datei `http/response.phos` direkt über `import .http:response`
ansprechen. Eine leere `__init__.phos` erlaubt den Import des Ordners und
stellt zunächst keine Namen bereit. Das Ordnermodul stellt seine eigenen
Definitionen und explizite Reexporte bereit.

```phos
# http/__init__.phos
from .response include status
```

Ein `import` bindet Namen nur lokal. Ein `include` bindet sie lokal und
stellt sie zusätzlich über das aktuelle Modul bereit. Für ein ganzes Modul
schreibst du `include .handlers:auth as login`, für ein einzelnes Symbol
`from .handlers:auth include verify as check`. Ein Modulpfad nach `include`
beginnt mit einem Punkt. Mehrere Module lassen sich wie bei `import` bündeln.

```phos
include:
    .handlers:auth as login
    .handlers:profile
```

Der Alias gilt auf der jeweiligen Ebene. Ein Name darf nicht zugleich auf
ein anderes Modul oder eine eigene Definition verweisen. Jeder Ordner
entscheidet in seinem eigenen Einstieg, welche Namen er weiterreicht.

Im Beispiel mit `response` ist `status` über `http:status()` erreichbar. Weitere Namen aus
`response.phos` bleiben im Untermodul. Die Datei `main.phos` dient als
Programmeinstieg. Sie ersetzt beim Import eines Paketordners keine
`__init__.phos`.

Mit `--file PFAD` akzeptieren `run`, `build`, `check`, `emit` und `bench`
eine Einstiegsdatei mit beliebiger Endung oder ganz ohne Endung. Es gelten
die Phos-Sprachregeln. Der Schalter erweitert weder die Modulsuche noch
die automatische Erkennung von Quelldateien.

Für eine explizit angegebene Datei sucht Phos aufwärts nach `phos.toml`.
Ohne Manifest kann ein einzelnes Programm relative Nachbarmodule laden.
Projektabsolute und externe Importe benötigen ein Manifest. Ein vorhandenes
fehlerhaftes Manifest bleibt ein Fehler.

| Befehl | Ziel |
| --- | --- |
| `phos build` | `main.phos`, ersatzweise `__init__.phos` |
| `phos build .` | `__init__.phos` im aktuellen Ordner |
| `phos build shop:orders` | Modul `orders` im Projekt `shop` |
| `phos run shop/orders` | Dasselbe Modul als Programm |
| `phos run ./main.phos` | Die ausdrücklich genannte Datei |

`run` verlangt ein Ziel mit einem eigenen parameterlosen `def main():`.
Eine importierte Funktion namens `main` reicht dafür nicht.

## Interne Module

Das Pfadsegment `_internal` begrenzt direkte Importe auf den übergeordneten
Ordner und dessen Unterordner im selben Paket. Bei verschachtelten Grenzen
gilt die innerste. Andere Namen mit führendem Unterstrich bleiben unverändert.

So darf `web/client.phos` mit `from ._internal:headers import parse` direkt
auf `web/_internal/headers.phos` zugreifen. In einer Datei neben `web/`
ist `from .web:_internal:headers import parse` unzulässig. Das gilt auch
für Importe mit Paketnamen und für Abhängigkeiten.

Mit `from ._internal:headers include parse` in `web/__init__.phos` kann
das Modul gezielt `web:parse` veröffentlichen. Die Prüfung erfolgt am Ort
des Reexports. Diese Regel betrifft die Modulauflösung. Sie schränkt den
Dateizugriff des Betriebssystems nicht ein.

## Manifest und Abhängigkeiten

```toml
[package]
name = "shop"

[deps]
db = { path = "../database" }
```

Jedes Paket löst seine Aliase im eigenen Manifest auf. Lokale Pfade
beginnen am Manifest. Ein Git-Repository veröffentlicht eine Bibliothek.
Im Stamm stehen `phos.toml` und der Bibliothekseinstieg `__init__.phos`.
Ein relativer Moduleintrag im Einstieg wie `include .lib:net_http`
stellt das Modul unter `"repo":net_http` bereit. Mit `as http` heißt es
`"repo":http`. Auch `from "repo" import http as h` bindet das Modul.
Ausgewählte Module werden direkt aufgelöst. Die übrigen Importe des
Einstiegs werden dafür nicht kompiliert. Der tatsächliche Dateipfad bleibt
ansprechbar. Reexporte sind keine Zugriffsbeschränkung.

Für eine Git-Quelle wählen `run` und `mod install` zuerst `main.phos`,
ersatzweise `__init__.phos` im Stamm. `--bin cmd:server` wählt ausdrücklich
`cmd/server.phos` oder `cmd/server/__init__.phos`. Das gewählte Modul
definiert selbst `def main():`. Der letzte Modulname ist der Installationsname.
Mehrere Programme teilen sich den Git-Stand der Bibliothek.

Die Quelle `example.org/team/database@0.5.0` wählt den Tag `v0.5.0`.

`phos mod get ../phos_libs` trägt den lokalen Pfad relativ zum
Projektmanifest ein. Der Paketname wird zum Alias. Der Aufruf erfolgt
ohne Netzwerkzugriff. Für Git-Quellen ergänzt `phos mod get` das Manifest
und fixiert Commits in `phos.lock`. `phos mod update ALIAS` wählt den
neuesten stabilen Git-Tag, auch bei einer neuen Hauptversion.
Manifest und Lockdatei gehören gemeinsam in die Versionsverwaltung.
Im Manifest verlangt eine Git-Quelle eine konkrete Version oder einen
vollständigen Commit. Die CLI löst `@latest` einmalig zum neuesten stabilen
Tag auf. Ein vorhandener Pin bleibt auch bei verschobenem Tag verbindlich.

Bei `quelle@current` lösen `mod get`, `run` und `mod install` den Standardbranch einmalig zu einem
Commit auf. `mod get` speichert diesen Commit in Manifest und Lockdatei.
`run` und `mod install` verändern die Dateien des aufrufenden Projekts nicht.
Der Store hält jede Git-Abhängigkeit separat. Ein relativer Pfad in einem
geladenen Paket darf dessen Paketordner nicht verlassen.
`phos mod list` zeigt direkte Abhängigkeiten. `phos mod graph` zeigt aktive
Importe des ausgewählten Ziels und Profils. `phos mod vendor` legt fixierte
Git-Pakete unter `vendor/phos/` ab. Lokale Pfade bleiben bestehen.
Mehr zur Auswahl der Versionen liefert `phos skill packages`.

## Deklarierte Compilerversion anzeigen

Optional kann ein Projekt in `[package]` zusätzlich `phos = "0.0.2"`
als exakte Basisversion angeben. `phos toolchain version [PFAD]` gibt
nur diesen Hinweis aus der nächsten `phos.toml` aus, beispielsweise `0.0.2`.
Er akzeptiert drei numerische Komponenten ohne führende Nullen sowie
einfache einzeilige Manifest-Schreibweise. Ein fehlender oder ungültiger
Hinweis ist bei dieser ausdrücklichen Abfrage ein Fehler. Die Abfrage
benötigt eine reguläre Manifestdatei von höchstens 1 MiB.

Der Hinweis ist keine Paketversion und ändert weder normale Builds noch
bisherige Projekte ohne Versionshinweis. Er gibt keine Auskunft über
installierte Compiler. `phos --version` zeigt weiterhin die Version des
laufenden Compilers. Es findet keine automatische Auswahl, Prüfung,
Ausführung oder Installation eines anderen Compilers statt.

## Standardbibliothek

Für Aufrufer sind `stdlib/bit.phos` und `stdlib/bit/__init__.phos`
gleichwertig. Beide definieren das Modul `bit`. Dasselbe gilt für
`stdlib/core/compute.phos` und `stdlib/core/compute/__init__.phos` mit
dem Pfad `core:compute`. Existieren beide Formen gleichzeitig, ist der
Import mehrdeutig. Die eingebauten Namen `build` und `core` bleiben belegt.
Doppelte Unterstriche sind in den Segmenten eines Stdlib-Paketnamens
unzulässig.

Die Dateien direkt neben `__init__.phos` werden nicht automatisch öffentliche
Stdlib-Module. Unter `_internal/` liegen interne Implementierungen. Der Einstieg
bestimmt, welche Namen öffentlich sind. So stellt
`from ._internal:insert include insert` in `bit/__init__.phos` die Funktion
`bit:insert` bereit. Ein direkter Import von `bit:_internal:insert` ist ungültig.
Das bleibt auch beim Wechsel von `_internal/insert.phos` zu
`_internal/insert/__init__.phos` so.

Ein absoluter Import wie `import core:compute` bleibt beim Verschieben
gleich. Relative Pfade beginnen immer im Ordner der importierenden Datei.
Beim Umzug einer Projektdatei von `bit.phos` nach `bit/__init__.phos` wird
daher aus `import .helper` ein `import ..helper`, wenn `helper.phos`
am bisherigen Ort bleibt.

Mit `import bit` lädst du die [Bitoperationen für U64](../stdlib/bit/__init__.phos).
`bit:shift_left(word, distance)` und `bit:shift_right(word, distance)` liefern
bei Abständen außerhalb von 0 bis 63 ein `Err`. Die Operatoren `<<` und `>>`
behalten ihre bisherige Fehlerbehandlung. Für lokale
Prüfungen kann `PHOS_STDLIB` auf einen passenden Quellbaum verweisen.
Eingebaute Typen und Funktionen wie `Int` und `print` bleiben direkt
verfügbar. [API-Abfragen](15-api.md) verwenden dieselben Herkunftsregeln
wie Importe. Ein Verzeichnisname allein ist keine API-Zusage.

Der [Stdlib-Index](stdlib/README.md)
führt die geplanten Libs und ihre Modulvorschläge auf.
