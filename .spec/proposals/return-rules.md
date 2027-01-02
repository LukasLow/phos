# Was soll `return` mit einem bereits passenden Wert tun?

Entwurf zur Diskussion. Die geltenden Regeln stehen in [Result](../03-errors.md)
und [Optionals](../04-optionals.md).

## Beispiel

```phos
def checked(value Int) -> Result[Int, Str]:
    if value < 0:
        return Err("negative")
    return value

def forward(value Int) -> Result[Int, Str]:
    return checked(value)?

def main():
    first := forward(7) || 0
    second := forward(-1) || 0
    print(first, second)
```

Die Ausgabe ist `7 0`. Für den negativen Wert gibt `?` den Fehler weiter.
Erst `main` setzt dafür den Ersatzwert `0` ein.

Beide Funktionen haben denselben Rückgabetyp. Ersetzt man in `forward`
die Rückgabe durch `return checked(value)`, versucht der Compiler trotzdem,
das Ergebnis als Erfolgswert vom Typ `Int` zu verpacken. Die Typprüfung
scheitert. Eine Funktion mit Rückgabetyp `Int?` kann dagegen das Ergebnis
einer anderen Funktion mit Rückgabetyp `Int?` direkt zurückgeben.

## Entscheidung

Soll ein Ausdruck mit genau dem deklarierten Rückgabetyp unverändert
zurückgegeben werden? Dann könnte `forward` einfach `return checked(value)`
schreiben. Alternativ könnte die Sprache das ausdrückliche Auspacken mit
`?` beibehalten und bei einer direkten Rückgabe einen passenden Hinweis geben.

Davon getrennt ist die Frage, ob `return value` einen einzelnen Erfolgswert
weiterhin automatisch in `Ok` verpackt. Bei einer expliziten Schreibweise
müsste die letzte Zeile von `checked` künftig `return Ok(value)` lauten.

Ein Prüfstein für beide Entscheidungen ist `Result[Result[Int, Str], Str]`.
Mit `return Ok(checked(value))` bleibt ein Fehler im inneren Ergebnis.
Bei `return Err("negative")` scheitert die äußere Funktion. Diese beiden
Fälle müssen auch nach einer Änderung unterscheidbar bleiben.
