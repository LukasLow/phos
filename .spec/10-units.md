# 10 — Einheiten & Dimensionen mit `type ... unit`

Die [Typdeklaration](05-types.md) mit `unit` verbindet eine Dimension mit einem Zahlentyp und benennt die
Skalen, in denen man Werte schreiben und ausgeben kann. Für Geld und
physikalische Größen gelten dieselben Regeln.

## Eine eigene Dimension definieren

```phos
type Money unit I64:
    base Cent "ct"
    Euro := 100 Cent "€"

def pay(price Money) -> Money:
    return price

def main():
    price := 100 Money.Euro + 50 Money.Cent
    fee Money := 12 Euro
    print(price.to(Money.Cent))    # 10050
    print(price.to(Money.Euro))    # 100.5
    print(pay(12 Euro) == fee)     # true
    print(price * 3, price // 2)   # 30150 5025
```

Jede Deklaration auf einem Zahlentyp erzeugt eine unabhängige Basisdimension.
Zwei Typen mit Speicherformat `I64` können also verschiedene Größen messen.
Die erste Zeile im Block legt mit `base` die kanonische Skala fest. Weitere
Skalen geben ein positives ganzzahliges oder rationales Vielfaches dieser
Basisskala an. Das Symbol in Anführungszeichen beschreibt die Skala. Im
Programm identifiziert der Skalenname den Wert.

Ein Suffix gehört unmittelbar zum Zahlenliteral. `12 Money.Euro` ist eindeutig.
Wenn der Zieltyp aus einer Bindung, einem Parameter, einem Feld oder einer
Rückgabe bekannt ist, genügt `12 Euro`. Allein in `price := 12 Euro` fehlt
dieser Kontext. Auch `2 * price Money.Cent` ist ein Fehler, weil `price`
schon einen Typ hat.

## Exakte Skalierung

Der Compiler verarbeitet Dezimalstellen, Zähler und Nenner als ganze Zahlen
und kürzt vor der Multiplikation. So ergibt `0.29 Money.Euro` exakt 29 Cent.
Bei einer Skala `Third := 1/3 Cent "⅓ ct"` sind `3 Money.Third` gültig,
`1 Money.Third` ergibt einen Fehler. Für `F64` wird erst der skalierte Wert
auf die nächste darstellbare Zahl gerundet, bei Gleichstand zur geraden
Mantisse. Ein Überlauf der geprüften `u128`-Zwischenrechnung oder des
ganzzahligen Zieltyps führt zu einem Compilerfehler.

## Produkte, Quotienten und lokale Zwischenergebnisse

```phos
type Length unit F64:
    base M "m"
    Km := 1000 M "km"
    Cm := 1/100 M "cm"

type Time unit F64:
    base Sec "s"
    Min := 60 Sec "min"
    Hr := 3600 Sec "h"

type Speed unit Length / Time:
    base Mps "m/s"
    Kph := 5/18 Mps "km/h"

type Accel unit Length / Time / Time:
    base Mps2 "m/s²"

def main():
    speed := 100 Length.Km / 2 Time.Hr
    square := speed * speed
    original := square / speed
    print(speed.to(Speed.Kph))
    print(original.to(Speed.Mps))
```

Die Dimension ist ein Vektor ganzzahliger Exponenten der Basisdimensionen.
`*` addiert die Exponenten, `/` subtrahiert sie. Bei einer Kette werden
die Faktoren von links nach rechts verarbeitet. Die beteiligten Dimensionen
müssen denselben Zahlentyp verwenden. Das Produkt oder der Quotient der
Basisskalen bestimmt die Basisskala des abgeleiteten Typs.

- Addition, Subtraktion und Vergleiche verlangen gleiche Dimensionen.
  `100 Length.Km + 500 Length.M` ergibt 100500 Meter. `Length + Time` ist ein Fehler.
- Multiplikation und Division durch Skalare erhalten die Dimension.
  `//` teilt einen ganzzahligen Basiswert durch einen ganzzahligen Skalar.
- `dist / time` ergibt `Speed`, `speed * time` ergibt `Length`.
  Heben sich alle Exponenten auf, entsteht ein Skalar.
- Lokale Variablen und Teilausdrücke dürfen unbenannte Dimensionen tragen.
  `square := speed * speed` ist gültig. `square / speed` ergibt wieder
  `Speed`. Eine Rückgabe von `square` als `Speed` scheitert ebenso wie
  die Übergabe einer Länge an einen Geschwindigkeitsparameter.

## Ausgabe in einer anderen Skala

Die Einheiten des Beispiels sind im selben Modul definiert. Für diese Umrechnung wird kein Bibliotheksmodul benötigt.

`.to(Typ.Skala)` liefert eine Zahl. Die ganzzahlige Basisskala behält ihren
Zahlentyp. Für andere Skalen und Gleitkommawerte ist das Ergebnis `F64`.
Ein Ziel mit anderer Dimension wie `dist.to(Speed.Kph)` ergibt einen
Compilerfehler. `print` zeigt den Zahlenwert ohne angehängtes Symbol.

## Darstellung im Programm

Der Rust-Code enthält pro Einheitentyp einen transparenten `Copy`-Typ mit
einem einzigen Zahlenfeld. Literale enthalten schon den
kanonischen Wert. Die Rechenoperationen arbeiten direkt auf den Zahlenfeldern.
Exponenten, Skalennamen und Symbole belegen im Wert keinen Laufzeitspeicher.
Nur die explizite Ausgabe in einer anderen Skala erfordert eine Umrechnung.
