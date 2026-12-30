# one · Eine Variante auswählen

In Phos kann jede Variante eigene Daten tragen. In dieser
`main.phos` braucht nur die Variante `Hex` eine Zeichenkette.

```phos
type Color one:
    Hex(code Str)
    Black

def label(color Color) -> Str:
    return match color:
        Hex(_): "hex"
        Black: "black"

def main():
    farbe Color := Hex("#ffaa00")
    print(label(farbe))
```

Der Zieltyp `Color` macht die Variante `Hex` eindeutig. Der Unterstrich
verwirft den Farbcode, weil für die Ausgabe `hex` nur die Variante zählt.
Ergänzt du eine weitere Variante, braucht auch sie einen Zweig im `match`.
