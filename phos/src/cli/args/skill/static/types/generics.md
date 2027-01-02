# Generics und optionale Contracts

```phos
type User all:
    name Str

def User.display(self) -> Str:
    return self.name!copy

def label[Item](value Item) -> Str:
    return value.display()

def main():
    print(label(User("Lukas")))
```

Der Compiler leitet aus dem Aufruf und der Rückgabe ab, dass `Item` eine
Methode `display(self) -> Str` braucht. `label(User("Lukas"))` liefert
`Lukas`. Mit `label(42)` schlägt die Übersetzung am Aufruf fehl.
Ein zweiter Typ mit derselben Methode funktioniert ohne Registrierung.

## Eine Anforderung benennen

```phos
contract Printable:
    has:
        display(self) -> Str

def label[Item Printable](value Item) -> Str:
    return value.display()
```

Ersetze im ersten Beispiel die Funktion `label` durch diesen Block.
`contract` ist ein reserviertes Schlüsselwort. Bei der Umstellung von
`type Printable contract:` genügt es, die Kopfzeile zu ersetzen.
Unter `has:` steht nur die geforderte Signatur. Den Code liefert
`def User.display`. Ein Contract verlangt jede aufgeführte Methode, selbst wenn
der aktuelle Funktionskörper nur eine davon verwendet. Weitere Anforderungen
aus dem Funktionskörper kommen hinzu. `api` dokumentiert und prüft separat
die öffentliche Signatur und bleibt optional.

- `from .traits import Printable` macht einen Contract in einem anderen Modul verfügbar.
- `[Item Printable & Clone]` kombiniert Anforderungen. `Clone` und `Ord`
  bleiben eingebaute Schranken.
- Für Änderungen am Empfänger verwende `self!mut`, einen Parameter wie
  `value Item!mut` und am Aufrufort `update(value!mut)`.
- `phos api search Printable --kind contract` sucht die Deklaration.

## Umfang

Die Ableitung gilt für freie generische Funktionen mit direkten Parametern
wie `value Item`. Unterstützt sind unter anderem direkte Methodenaufrufe,
Weitergabe an generische Funktionen über Modulgrenzen, Vergleiche und
arithmetische Operationen wie `+`, `-`, `*`, `//` und `%` auf zwei
Parametern desselben Typs. Für Zahlen gelten die Rechenregeln von Phos.

Rückgabetypen ergeben sich zum Beispiel aus `return`, einer typisierten
Bindung oder einer Bedingung. Für komplexere Argumente und Zwischenergebnisse
kann ein benannter Contract die Methodensignatur festlegen. Methoden auf
Elementen in `List[Item]`, generische Methoden in Contracts und dynamische
Contract-Werte sind noch offen. Explizite Signaturen können mit `!read` oder
`!mut` aus dem Empfänger ausleihen.

Bei einem Aufruf mit `?` bestimmt die typisierte Bindung den Erfolgstyp
und die umgebende Funktion den Fehlertyp. In einer Funktion mit Rückgabe
`Result[Int, IoErr]` verlangt `part ReadOutcome := src.read(buf!mut)?`
also `Result[ReadOutcome, IoErr]` von der Methode. Ein Ausschnitt wie
`buf[0..count]` aus einer Liste oder Slice von Bytes liefert als
Methodenargument `Slice[U8]`. Beide Anforderungen sind ohne benannten
Contract ableitbar.
