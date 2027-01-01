# Lokale Module

Lege neben `main.phos` eine Datei `gruss.phos` an.

```phos
def hallo():
    print("Guten Morgen")
```

In `main.phos` importierst du die Funktion relativ zum aktuellen Modul.

```phos
from .gruss import hallo

def main():
    hallo()
```

`phos run ./main.phos` gibt `Guten Morgen` aus. Der Punkt in `.gruss`
bezieht sich auf den Ordner der importierenden Datei. Ein explizites
Dateiziel kannst du ohne Manifest starten. Der Dateiordner ist dann
die Wurzel und projektabsolute oder externe Paketimporte benötigen ein
Manifest. Bei einem Paket namens `meinproj` kannst du auch `from "meinproj":gruss import hallo` schreiben.

Du kannst `gruss.phos` nach `gruss/__init__.phos` verschieben.
`import .gruss` bleibt dabei gleich. Weitere Dateien im Ordner sind
eigene Module. Bündle ihre Namen explizit in `__init__.phos`, zum Beispiel
mit `from .morgen include hallo`. Mit `include .morgen as frueh` reichst
du das ganze Modul als `frueh` weiter. Beide Namen sind auch lokal nutzbar.
Ein gewöhnlicher `import` bindet Namen nur in der aktuellen Datei. Ohne `__init__.phos` hat der Ordner selbst
keine API.
Vermeide es, gleichzeitig `gruss.phos` und `gruss/__init__.phos` anzulegen.
Das macht die Auflösung mehrdeutig. Beim Bauen verwendest du `phos build meinproj:gruss`.
Für `run` und `mod graph` bleibt der Schrägstrich als Modultrenner erhalten.

## Modul oder Wert?

Ein Doppelpunkt wählt einen Namen aus einem importierten Modul. Ein Punkt
greift auf ein Feld, eine Methode oder ein Typmitglied zu. Die Schreibweise
entscheidet auch dann, wenn ein Modul und ein lokaler Wert gleich heißen.

```phos
import .gruss as greeting

def main():
    names := ["Ada", "Lin"]
    greeting:hallo()
    print(names.len())
```

Die Ausgabe ist „Guten Morgen“ und dann 2. Der Alias „greeting“ steht für ein
Modul, die Variable „names“ enthält eine Liste.

| Was liegt vor? | Schreibweise |
| --- | --- |
| Lokales Modul nach `import .gruss` | `gruss:hallo()` |
| Einzelner Name nach `from .gruss import hallo` | `hallo()` |
| Feld eines Werts | `user.name` |
| Variante eines importierten Typs | `palette:Color.Red` bei entsprechendem Typ im Modul `palette` |

Ein Parameter hat bei einem Punktzugriff Vorrang vor einem gleichnamigen
Typalias. Die Schreibweise `wert.methode()` ruft dann die Methode des
Parameters auf. Auch Einheitenskalen sind Typmitglieder. Bei einer Einheit
aus einem lokalen Modul, etwa `1 wallet:Money.Cent`, muss der Name
`wallet` durch einen Modulimport gebunden sein.

Ein Alias ersetzt den ursprünglichen Modulnamen. Nach `import build as info`
liefert `info:PROFILE` das aktive Profil, auch in einem `match`-Muster.
Zwei Module dürfen diesen Alias nicht gleichzeitig belegen.
Wähle auch für ein reguläres Modul und einen Typ verschiedene Namen.
Bei einem direkt importierten Typ bleibt der Punkt erhalten. Nach
`from .paint import Color as Shade` heißt die Variante `Shade.Red` im
Ausdruck und im Muster. Ein Einzelimport bindet nur die
aufgeführten Namen. Das Modul selbst ist dadurch nicht als Präfix verfügbar.

In einem `match` bleibt eine importierte Konstante ein Modulzugriff.
Für eine in `helper.phos` definierte Konstante `ANSWER` und `import .helper`
beginnt der Arm mit `helper:ANSWER:`. Der letzte Doppelpunkt leitet den
Arm ein. Auch bei einem exportierten Signaltyp ist der Doppelpunkt richtig,
etwa `state:State` nach `import .state`. Entscheidend ist, ob der erste
Name ein Modul oder ein Typ ist, unabhängig von der Großschreibung des
zweiten Namens. Bei der Variante `palette:Color.Red:` bleibt der Punkt vor `Red`.
Ein Fehlername in `|| match err:` ist im gesamten Fehlerzweig ein lokaler
Wert. Seine Methoden behalten den Punkt, selbst wenn es einen Alias `err` gibt.

### Bestehenden Code umstellen

Nach `import .gruss` lehnt der Compiler die frühere Schreibweise
`gruss.hallo()` ab und schlägt `gruss:hallo` vor. Mit
`phos lint --fix --dry-run ./main.phos` siehst du die einzelnen Änderungen.
Prüfe sie, wende sie mit `phos lint --fix ./main.phos` an und führe danach
`phos check ./main.phos` aus. Ersetze Punkte nie pauschal. Der führende
Punkt bei einem relativen Import bleibt erhalten, ebenso jeder echte
Methodenaufruf. `phos fmt` entscheidet nicht über die Namensauflösung.

## Herkunft eines Imports

Ein Name ohne führenden Punkt oder Anführungszeichen bezeichnet ein eingebautes
Modul wie `build` oder einen Pfad der Standardbibliothek.
Dieser Entwicklungsstand liefert noch keine Standardbibliothek mit.

Die erste Ebene der Standardbibliothek dient nur der Gruppierung. Beim
geplanten Pfad `web:http` ist `web` der Namensraum und `http` das Modul.
Nur das Modul kann APIs exportieren. Für eine lokale Datei `math.phos`
schreibst du `import .math`. Zwei Punkte wie in `..common` gehen einen Ordner höher.

Nur der Projektname oder ein Alias aus `[deps]` in `phos.toml` steht in
doppelten Anführungszeichen. Nach dem Doppelpunkt folgen die Untermodule.
Ohne `as` gilt der letzte Name im Pfad. Für ein Projekt `meinproj` mit
der Abhängigkeit `database` kannst du die Formen kombinieren.

```phos
import:
    "meinproj":api
    "database":client as db
    .math as local
from "database":client import connect as open_db
```

`import "database"` lädt den Paketeinstieg. Ein unbekannter Name ist ein
Fehler. Bei gleicher Benennung von Projekt und Abhängigkeit braucht die
Abhängigkeit einen anderen Alias. Der Compiler wechselt bei der Suche nie
die Herkunft. Entferne bei älterem Code das Präfix `std:` und ergänze bei
lokalen Dateien den führenden Punkt.

## Eingebaute Bitoperationen

`core:compute` stellt Compiler-Hooks und Intrinsics für einzelne U64-Werte
bereit. Der Import funktioniert ohne installierte Standardbibliothek.
`phos api docs core:compute` zeigt alle sieben Signaturen und Beispiele.

```phos
import core:compute

def main():
    word U64 := 13
    print(compute:popcount(word))
    print(compute:rotate_left(word, 1))
```

Die Ausgabe ist `3` und dann `26`. Zählfunktionen liefern `Int`, die übrigen
Funktionen `U64`. Rotationen verwenden den Abstand modulo 64. Negative
Abstände drehen in die Gegenrichtung.
