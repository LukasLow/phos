# 05 — Eigene Typen und Regeln

`type` definiert einen Typ. Mit [`contract`](#generische-funktionen-und-benannte-anforderungen) benennst du Anforderungen an Typparameter.

| Form | Bedeutung |
|---|---|
| `type Point all:` | Alle deklarierten Felder gehören zum Wert |
| `type Message one:` | Genau eine Variante ist aktiv |
| `type Rights any:` | Eine Kombination von Merkmalen, auch die leere Menge |
| `type UserId Str` | Eigenständiger Typ auf Grundlage von `Str` |
| `type Percent Int where self in 0..=100` | Eigenständiger Typ mit geprüfter Bedingung |

## Verbundtypen und Methoden

```phos
type Point all:
    horizontal Int
    vertical Int

def Point.origin() -> Point:
    return Point(horizontal=0, vertical=0)

def Point.shift(self!mut, amount Int):
    self.horizontal += amount

def main():
    point := Point.origin()
    point.shift(4)
    print(point.horizontal, point.vertical)
```

Pro Zeile steht ein Feld. Ein feldloser Signaltyp wie `type Shutdown all` benötigt weder Doppelpunkt noch Block. Sein Wert heißt `Shutdown`. [Objektblöcke](16-object-blocks.md) beschreiben Standardwerte und die schrittweise Konstruktion.

Methoden stehen außerhalb des Typblocks. Eine Typfunktion wie `Point.origin` benötigt keinen Empfänger. Eine Methode mit `self` liest den Empfänger, `self!mut` verändert ihn und `self!take` übernimmt ihn. Siehe [Besitz](02-ownership.md).

Ein importierter Typ kann im importierenden Modul zusätzliche Methoden erhalten. Nach `from .model import Point` beginnt eine solche Definition mit `def Point.shift(...)`. Nach `import .model` lautet der qualifizierte Typ `model:Point`. Die sichtbaren Erweiterungen folgen dem Importweg. Zwei sichtbare Methoden mit demselben Namen für denselben Typ sind mehrdeutig.

## Varianten mit one

```phos
type Message one:
    Data(count Int)
    Closed

def size(message Message) -> Int:
    return match message:
        Data(count): count
        Closed: 0

def main():
    first Message := Data(12)
    print(size(first), size(Closed))
```

`Data` enthält hier eine Ganzzahl, `Closed` keine Nutzdaten. Der erwartete Typ steht bei einer typisierten Bindung, einem passenden Parameter, einer Rückgabe oder im Muster bereits fest. Andernfalls qualifiziert man die Variante, etwa mit `Message.Data(12)`. Die Fallunterscheidung muss jede Möglichkeit behandeln. Ein Auffangarm `_` kann mehrere verbleibende Fälle übernehmen.

## Merkmale mit any

```phos
type Rights any:
    Read
    Write
    Delete
    Editor := Read + Write

def main():
    rights := Rights.Read + Rights.Write
    print(rights == Rights.Editor)
    rights -= Rights.Write
    print(Rights.Read in rights, Rights.Write in rights)
```

Der Compiler stellt die Merkmale als Bitmaske dar. `+` vereinigt sie, `-` entfernt sie. `+=` und `-=` ändern eine vorhandene Bindung. `in` prüft die Mitgliedschaft. Benannte Kombinationen wie `Editor` verwenden die bereits definierten Einzelmerkmale.

## Eigene Identität und where

`type UserId Str` und `type OrgId Str` unterscheiden zwei Verwendungszwecke desselben Basistyps. `UserId("ada")` erzeugt eine Benutzerkennung. `.value` liest den zugrunde liegenden Wert. Die beiden Kennungen sind nicht austauschbar. Methoden des Basistyps werden nicht geerbt.

```phos
type Percent Int where self in 0..=100

type Interval all:
    begin Int
    end Int
    where begin <= end

def parse_percent(raw Int) -> Percent || Str:
    if raw < 0 or raw > 100:
        fail "außerhalb des Bereichs"
    return Percent(raw)

def main():
    rate := parse_percent(75) || Percent(0)
    interval := Interval(begin=10, end=20)
    print(rate.value, interval.end)
```

Die Prüfung geschieht bei der Konstruktion. Bekannte Literale und konstante Ausdrücke lassen sich direkt beurteilen. Für variable Werte braucht der Compiler einen sichtbaren Nachweis, etwa den frühen Rücksprung in `parse_percent`. Auch ein passender Test mit einer Prädikatfunktion kann als Nachweis dienen.

Eine Änderung des geprüften Werts, einschließlich eines schreibenden Methodenaufrufs, kann den Nachweis aufheben. Unabhängige Werte behalten ihre Nachweise. Bei einem eigenen Typ mit `where` ist `.value` gegen Schreibzugriffe geschützt. Das schließt enthaltene Felder, Elemente und `!mut` ein. Eine vollständige Neukonstruktion darf einen solchen Wert ersetzen.

Bei Bereichen schließt `..=` das Ende ein und `..` es aus. Auch Gleitkommazahlen können eine Bereichsbedingung erhalten. Als Schleifenbereich sind nur diskrete Zahlen zulässig.

## Generische Funktionen und benannte Anforderungen

Eine freie Funktion kann Typparameter in eckigen Klammern angeben. Bei
`def label[Item](value Item) -> Str:` steht `Item` für den konkreten Typ
des Arguments. Verwendet der Funktionskörper `return value.display()`,
ergibt sich daraus die Anforderung einer Methode, die einen Text liefert.

Mit `contract Printable:` erhält eine Gruppe von Anforderungen einen
Namen. Der Contract enthält genau einen `has:`-Block mit mindestens einer
Methodensignatur. Jede Signatur nennt den Empfänger, die Parameter und
gegebenenfalls den Rückgabetyp. Sie hat weder `def` noch einen Funktionsrumpf.
Die Implementierung steht am konkreten Typ.

```phos
contract Printable:
    has:
        display(self) -> Str

type Invoice all:
    number Int

def Invoice.display(self) -> Str:
    return f"Rechnung {self.number}"

def label[Item Printable](value Item) -> Str:
    return value.display()

def main():
    print(label(Invoice(42)))
```

Der Aufruf gibt `Rechnung 42` aus. Die passende Methode genügt. Eine
Registrierung des Typs beim Contract ist nicht erforderlich. Alle im
Contract aufgeführten Methoden müssen vorhanden sein, auch wenn die
Funktion nur einen Teil davon aufruft. Die Methoden müssen zum erwarteten
Empfänger, zu den Parametern und zum Rückgabetyp passen.

`[Item Printable & Clone]` kombiniert die benannte Anforderung mit
Kopierbarkeit. Benannte Anforderungen lassen sich über Modulgrenzen
importieren. Die abgeleiteten Anforderungen aus dem Funktionskörper
bleiben wirksam. Das [Beispiel mit mehreren Modulen](../examples/generics/main.phos)
zeigt die Weitergabe zwischen generischen Funktionen.

Ein Contract dient als Schranke für Typparameter. Er hat keinen Konstruktor.
`contract` ist ein reserviertes Schlüsselwort. Ändere bei bestehenden
Deklarationen nur die Kopfzeile von `type Printable contract:` in
`contract Printable:`. Der `has:`-Block und die Implementierung
`def Invoice.display` bleiben unverändert.

Ein [API-Vertrag](15-api.md) dokumentiert die Zusagen einer Funktion
oder eines Templates gegenüber deren Aufrufern.
