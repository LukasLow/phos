# 03 — Erfolg und Fehler zurückgeben

`-> Int || Str` bedeutet, dass eine Funktion entweder eine Ganzzahl oder einen Fehlertext liefert. Ein eigener Fehlertyp mit `one` eignet sich, wenn der Aufrufer verschiedene Ursachen gezielt behandeln soll.

```phos
type InputError one:
    Missing
    Negative(amount Int)

def read_count(amount Int) -> Int || InputError:
    if amount == 0:
        fail InputError.Missing
    if amount < 0:
        fail InputError.Negative(amount)
    return amount

def twice(amount Int) -> Int || InputError:
    value := read_count(amount)?
    return value * 2

def main():
    first := twice(3) || 0
    second := twice(0) || 0
    third := twice(-4) || match:
        InputError.Missing: 0
        InputError.Negative(number): -number
    print(first, second, third)
```

Die Ausgabe ist `6 0 4`. Der erste Aufruf liefert einen Erfolg, der zweite nimmt den Ersatzwert. Der dritte Aufruf reicht den Fehler aus `read_count` unverändert durch `twice`. Erst `main` liest den enthaltenen Betrag aus.

## Rückgabe und Weiterreichen

In `-> T || E` legt `return` einen Erfolg vom Typ `T` fest. `fail` beendet die Funktion mit einem Fehler vom Typ `E`. Das gilt auch bei `-> Str || Str`. Das Schlüsselwort entscheidet, welcher Fall vorliegt. `fail` erwartet einen Fehlerwert und ist wie `return` ein reserviertes Schlüsselwort. Bisherige Variablen, Fehlerbindungen oder Funktionen namens `fail` müssen umbenannt werden, etwa von `|| match fail:` zu `|| match failure:`.

Das Ergebnis eines Aufrufs hat den Typ `Result[T, E]`. Die bisherige Schreibweise `-> Result[T, E]` mit `return Err(error)` und `return value` bleibt gültig. In der neuen Schreibweise entfallen die äußeren Konstruktoren `Ok` und `Err`. Bei der Umstellung wird aus `return Ok(value)` ein `return value` und aus `return Err(error)` ein `fail error`.

Bei `-> Result[Int, Str] || Str` ist der Erfolgswert selbst ein Ergebnis. `return inner()` erhält dessen Fehler im inneren Ergebnis. Nur `fail "outer"` wählt hier ausdrücklich den äußeren Fehler. Die bisherige Schreibweise `-> Result[Result[Int, Str], Str]` verlangt weiterhin ein ausdrückliches `return Ok(inner())` für den äußeren Erfolg.

`call()?` liefert den Erfolgswert oder verlässt die aufrufende Funktion mit dem Fehler. Die aufrufende Funktion braucht dafür einen kompatiblen Fehlertyp. Schreibe `return call()?`, um den Erfolg zurückzugeben und einen Fehler weiterzureichen. `return call()` würde das gesamte Ergebnis als Erfolgswert behandeln. Beim Verlassen der Funktion räumt Phos die noch eigenen Werte nach den [Besitzregeln](02-ownership.md) auf.

Eine alleinstehende Anweisung `save()?` setzt den Erfolgstyp `None` voraus. Auch eine Funktion mit `Result[None, Str]` braucht im Erfolgsfall ein ausdrückliches `return None`. Ein ungenutztes Ergebnis darf nicht still verschwinden. `_ := save()` verwirft es bewusst. Bei `Result[None, Str]` ist auch `save() || None` möglich.

## Ersatzwerte und Fallunterscheidung

Die rechte Seite von `||` läuft ausschließlich im Fehlerfall. Das gilt auch dann, wenn der Ersatzwert erst durch einen weiteren Funktionsaufruf entsteht. `||` gehört auf die äußere Ebene der Bindung oder Rückgabe. Binde den Wert vor einer Rechnung oder der Übergabe als Argument an einen Namen.

`|| match:` prüft die Fehlerursache ohne zusätzliche Bindung. Bei `|| match failure:` ist der vollständige Fehler im jeweiligen Arm unter dem frei gewählten Namen `failure` verfügbar. Die Arme müssen alle Fälle abdecken. `_` erfasst den Rest. Ein Arm kann einen Ersatzwert liefern oder den aktuellen Pfad mit `return` oder `fail`, in einer Schleife auch mit `break` oder `continue`, beenden.

## Fehlertypen verbinden

```phos
type ReadError one:
    Missing

type AppError one:
    Invalid
    from ReadError

def read_setting() -> Int || ReadError:
    fail ReadError.Missing

def configure() -> Int || AppError:
    setting := read_setting()?
    return setting

def main():
    value := configure() || match failure:
        AppError.ReadError(_): 10
        AppError.Invalid:
            print(failure)
            0
    print(value)
```

Im Funktionskopf darf rechts von `||` genau ein Fehlertyp stehen. Mehrere Ursachen lassen sich in einem gemeinsamen `one`-Typ mit eigenen Varianten und mehreren `from`-Einträgen zusammenfassen.

`from ReadError` stellt einen eindeutigen Umwandlungsweg für `?` bereit. Die ursprüngliche Ursache bleibt eingebettet. Eine Kette solcher Umwandlungen ist möglich. Der Compiler weist Zyklen und mehrere konkurrierende Wege vom selben Quelltyp zum Ziel zurück.

Am Programmeinstieg kann `def main() -> None || AnyErr:` verschiedene Fehler sammeln. Ein zurückgegebener Fehler erscheint auf der Standardfehlerausgabe und beendet das Programm mit einem von null verschiedenen Status.

Ein fehlender Wert ohne Fehlerursache gehört zu den [optionalen Werten](04-optionals.md).
