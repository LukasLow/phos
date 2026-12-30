# 03 — Fehler mit Result behandeln

`Result[Int, Str]` bedeutet, dass eine Funktion entweder eine Ganzzahl oder einen Fehlertext liefert. Ein eigener Fehlertyp mit `one` eignet sich, wenn der Aufrufer verschiedene Ursachen gezielt behandeln soll.

```phos
type InputError one:
    Missing
    Negative(amount Int)

def read_count(amount Int) -> Result[Int, InputError]:
    if amount == 0:
        return Err(InputError.Missing)
    if amount < 0:
        return Err(InputError.Negative(amount))
    return amount

def twice(amount Int) -> Result[Int, InputError]:
    value := read_count(amount)?
    return value * 2

def main():
    first := twice(3) || 0
    second := twice(0) || 0
    third := twice(-4) || match err:
        InputError.Missing: 0
        InputError.Negative(number): -number
    print(first, second, third)
```

Die Ausgabe ist `6 0 4`. Der erste Aufruf liefert einen Erfolg, der zweite nimmt den Ersatzwert. Der dritte Aufruf reicht den Fehler aus `read_count` unverändert durch `twice`. Erst `main` liest den enthaltenen Betrag aus.

## Rückgabe und Weiterreichen

Bei einem einfachen `Result` verpackt `return value` den Erfolgswert in `Ok`. `return Err(error)` markiert den Fehlerfall. Für einen verschachtelten Ergebnistyp wie `Result[Result[Int, Str], Str]` muss die äußere Erfolgshülle explizit mit `Ok(...)` angegeben werden.

`call()?` liefert den Erfolgswert oder verlässt die aufrufende Funktion mit dem Fehler. Dazu muss deren äußerer Rückgabetyp ebenfalls ein `Result` mit kompatiblem Fehlertyp sein. Beim Verlassen der Funktion räumt Phos die noch eigenen Werte nach den [Besitzregeln](02-ownership.md) auf.

Eine alleinstehende Anweisung `save()?` setzt den Erfolgstyp `None` voraus. Auch eine Funktion mit `Result[None, Str]` braucht im Erfolgsfall ein ausdrückliches `return None`. Ein ungenutztes Ergebnis darf nicht still verschwinden. `_ := save()` verwirft es bewusst. Bei `Result[None, Str]` ist auch `save() || None` möglich.

## Ersatzwerte und Fallunterscheidung

Die rechte Seite von `||` läuft ausschließlich im Fehlerfall. Das gilt auch dann, wenn der Ersatzwert erst durch einen weiteren Funktionsaufruf entsteht. `||` gehört auf die äußere Ebene der Bindung oder Rückgabe. Binde den Wert vor einer Rechnung oder der Übergabe als Argument an einen Namen.

`|| match err:` bindet den Fehler an einen frei gewählten Namen. Die Arme müssen alle Fälle abdecken. `_` erfasst den Rest. Ein Arm kann einen Ersatzwert liefern oder den aktuellen Pfad mit `return`, in einer Schleife auch mit `break` oder `continue`, beenden.

## Fehlertypen verbinden

```phos
type ReadError one:
    Missing

type AppError one:
    Invalid
    from ReadError

def read_setting() -> Result[Int, ReadError]:
    return Err(ReadError.Missing)

def configure() -> Result[Int, AppError]:
    setting := read_setting()?
    return setting

def main():
    value := configure() || match err:
        AppError.ReadError(_): 10
        AppError.Invalid: 0
    print(value)
```

`from ReadError` stellt einen eindeutigen Umwandlungsweg für `?` bereit. Die ursprüngliche Ursache bleibt eingebettet. Eine Kette solcher Umwandlungen ist möglich. Der Compiler weist Zyklen und mehrere konkurrierende Wege vom selben Quelltyp zum Ziel zurück.

Am Programmeinstieg kann `def main() -> Result[None, AnyErr]:` verschiedene Fehler sammeln. Ein zurückgegebener Fehler erscheint auf der Standardfehlerausgabe und beendet das Programm mit einem von null verschiedenen Status.

Ein fehlender Wert ohne Fehlerursache gehört zu den [optionalen Werten](04-optionals.md).
