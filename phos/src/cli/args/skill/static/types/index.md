# Typen

`Int` bezeichnet ganze Zahlen, `Float` Gleitkommazahlen, `Bool` die Werte
`true` und `false` und `Str` Zeichenketten. Eine Funktion benennt den
Parametertyp hinter dem Namen. Nach `->` folgt der Rückgabetyp.

```phos
def doppelt(zahl Int) -> Int:
    return zahl * 2

def main():
    ergebnis := doppelt(21)
    print(ergebnis)
```

Bei einer neuen Bindung mit `:=` ergibt sich der Typ aus dem Ausdruck.
Hier liefert `doppelt` ein `Int`. Du kannst das mit
`ergebnis Int := doppelt(21)` auch ausdrücklich festlegen.
Speichere das Beispiel als `main.phos`. `phos run ./main.phos` gibt 42 aus.

Für mehr binäre Genauigkeit stehen `F128`, `F256`, `F512`, `F1024`,
`F2048` und `F4096` bereit. Mit `wert F256 := 0.1` wird direkt aus
dem Quelltext auf das gewählte Format gerundet. Verwende für beide
Operanden dieselbe Breite. `Float` bleibt ein Alias für `F64`.

Für einen exakten Bruch gib den Typ an. Bei `teil Rational := 1 / 3`
ergibt `teil * 3` genau `1`. Ohne Typangabe ergibt `1 / 3` eine Gleitkommazahl.

## Welche Form passt zu meinen Daten?

- `phos skill types all` zeigt ein Rechteck, das Breite und Höhe zusammen besitzt.
- `phos skill types one` zeigt eine Farbe, bei der du eine Variante auswählst.
- `phos skill types generics` zeigt, wie dieselbe Funktion verschiedene Typen
  mit einer gemeinsamen Methode verarbeitet.

`phos api search --source core --kind type` listet eingebaute Typen.
Für die öffentliche Signatur einer Funktion lies `phos skill api contracts`.
