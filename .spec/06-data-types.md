# 06 — Zahlen, Texte, Sammlungen und Kontrollfluss

## Zahlentypen

| Familie | Typen |
|---|---|
| Ganze Zahlen mit Vorzeichen | `I8`, `I16`, `I32`, `I64`, `I128`, `I256`, `I512`, `I1024`, `I2048`, `I4096` |
| Ganze Zahlen ohne Vorzeichen | `U8`, `U16`, `U32`, `U64`, `U128`, `U256`, `U512`, `U1024`, `U2048`, `U4096` |
| Ganze Zahlen mit dynamischer Bitbreite | `BigInt` |
| Plattformabhängige Größe | `Usize` |
| Gleitkommazahlen | `F32`, `F64`, `BigFloat` (Entwurf) |

`Int` steht für `I64`, `Float` für `F64`. Ein nicht typisiertes Zahlenliteral in einer festen Bindung lässt sich in verschiedenen Zieltypen verwenden, solange der Wert hineinpasst. Ein bereits typisiertes Ganzzahlargument lässt sich erweitern, wenn der gesamte Quellbereich in den Zieltyp passt. So passt `U16` in `I32`. Ein kleines Exemplar von `I64` genügt dafür nicht. Die Erweiterung gilt weder für eine veränderbare Ausleihe noch automatisch für jedes Element eines Containers.

```phos
def widen(value I32) -> I32:
    return value

def main():
    LIMIT := 100
    small U8 := LIMIT
    count U16 := 65000
    print(small, widen(count))
    print(5 / 2, 5 // 2, -5 % 2)
```

`/` liefert bei der Division zweier Ganzzahlen einen Gleitkommawert. `//` schneidet Richtung null ab. Der Rest `-5 % 2` beträgt `-1`.

Ein bekannter Nullteiler bei `/`, `//` oder `%` ist ein Übersetzungsfehler. Auch `-0.0` zählt als null. Erkennbare ganzzahlige Überläufe in konstanten Ausdrücken mit feststehendem Typ meldet der Compiler frühzeitig. Dazu gehören die Division und der Rest des kleinsten vorzeichenbehafteten Wertes mit `-1`. Laufzeitprüfungen für dynamische Operationen gelten in Dev und Prod.

Bitweise Operationen verwenden `&`, `|`, `^`, `<<` und `>>`. Eine Verschiebung verlangt einen Abstand von null bis zur Bitbreite minus eins. `||` ist für [Ersatzwerte](03-errors.md) reserviert.

### Breite Ganzzahlen mit fester Bitbreite

Ab 256 Bit sind Ganzzahlen eigenständige Werte. Eine einfache Bindung leiht
einen vorhandenen Wert aus. Mit `word!copy` entsteht eine unabhängige Kopie.
Die Typen erfüllen die generische Anforderung `Clone`. Gibt eine Funktion
einen geliehenen Wert als eigene breite Ganzzahl zurück, erhält der Aufrufer
eine Kopie. Das gilt auch für den gewählten Zweig von `if` und `match`.

Für N Bit reicht der Wertebereich von −2^(N−1) bis 2^(N−1)−1 mit Vorzeichen
und von 0 bis 2^N−1 ohne Vorzeichen. `Int` bleibt ein Alias für `I64`.

```phos
def double(value U4096) -> U4096:
    return value << 1

def main():
    word U4096 := 340282366920938463463374607431768211456
    print(double(word) + 1, word)
```

Der Compiler prüft Dezimalliterale im Zieltyp der Bindung, des Parameters,
des Rückgabewerts oder des anderen Operanden. Bei Zahlen oberhalb von
`U128` muss dieser Typ oder `BigInt` aus dem Kontext hervorgehen. Bereits typisierte
Operanden müssen für breite Rechnungen in Breite und Vorzeichen übereinstimmen.
Auf Modulebene ist eine breite Konstante ein explizit typisiertes Dezimalliteral
wie `LIMIT U512 := 42`.

`+`, `-`, `*`, `//`, `%`, die bitweisen Operationen und Vergleiche lesen ihre
Operanden. Die unäre Negation ist den vorzeichenbehafteten Typen vorbehalten.
Verwende `//` für die Division. Eine automatische Umwandlung zu `Float` mit
`/` ist für breite Werte nicht vorgesehen. Überlauf und Division durch null
brechen die Ausführung in beiden Profilen ab.

Ein Shift verwendet einen ganzzahligen Abstand bis einschließlich `U128` oder
`I128` sowie `Usize`. Ungültige literale Abstände meldet der Compiler, dynamische
prüft die Laufzeit. Links herausgeschobene Bits entfallen. Rechts rückt bei
negativen Zahlen das Vorzeichen nach.

### BigInt

`BigInt` ist eine ganze Zahl mit Vorzeichen, deren Speicher bei Bedarf wächst.
Ein Literal bekommt diesen Typ durch die Bindung, einen Parameter, den
Rückgabetyp oder einen anderen Operanden. Bei einem typisierten Operanden
ist kein stiller Wechsel zwischen `BigInt` und festen Ganzzahlen erlaubt.
`Int` bleibt `I64`. Eine Modulkonstante braucht ein typisiertes Dezimalliteral.

```phos
def main():
    start BigInt := 1
    large := start << 5000
    print(large >> 5000, large % 3)
```

Der Compiler zerlegt Literale in Wörter. Eine Bindung leiht einen vorhandenen
Wert aus, `!copy` erzeugt eine unabhängige Kopie. Die Regeln für Rückgaben
und `Clone` entsprechen denen der breiten festen Ganzzahlen.

`+`, `-`, `*`, `//`, `%` und Vergleiche arbeiten ohne feste Bitgrenze.
Die Division schneidet Richtung null ab. Der Rest hat das Vorzeichen des
Dividenden, sofern er ungleich null ist. Ein Nullteiler bleibt ein Fehler.
`/` ist für `BigInt` unzulässig.

`&`, `|` und `^` verhalten sich wie im Zweierkomplement mit fortgesetztem
Vorzeichen. Ein Linksshift erweitert die Zahl, ein Rechtsshift erweitert
das Vorzeichen. Beispielsweise ergibt `-3 >> 1` im BigInt-Kontext `-2`.
Der Abstand muss eine nichtnegative native Ganzzahl sein, die in `Usize`
passt. Der verfügbare Speicher begrenzt die Größe eines Ergebnisses.

### BigFloat (Entwurf)

`BigFloat` speichert einen endlichen Wert als vorzeichenbehaftete Mantisse
mal zwei hoch Exponent. Der Exponent ist ein `I64`. Der erste Stand verwendet
128 Bit Genauigkeit einschließlich des führenden Bits. Die Wahl der Genauigkeit
im Phos-Quelltext ist noch offen. `Float` bleibt ein Alias für `F64`.

```phos
def main():
    before BigFloat := 9007199254740992.25
    after BigFloat := 9007199254740993.25
    print(after - before)
```

Das Beispiel gibt `1` aus. Der Compiler verwendet die ursprünglichen
Dezimalziffern und rundet den exakten Bruch einmal auf die binäre Genauigkeit.
Für Literale und jede einzelne Rechnung gilt Rundung zur nächsten darstellbaren
Zahl. Bei gleichem Abstand gewinnt die Mantisse mit geradem niederwertigstem
Bit. Ein hier bereits als `F64` typisierter Wert lässt sich nicht durch eine
nachträgliche Zuweisung präziser machen.

Unterstützt werden `+`, `-`, `*`, `/`, Vergleiche und die entsprechenden
zusammengesetzten Zuweisungen. Division durch null ist ein Fehler.
Ganzzahldivision, Rest, Shifts und bitweise Operatoren sind ausgeschlossen.
`BigFloat` hat dieselben Regeln für Ausleihen und `!copy` wie `BigInt`.

Zur Kontrolle zeigt der Entwurf den gespeicherten Wert in exakter
Dezimalschreibweise. Das kann etwa für `0.1` viele Stellen ergeben.
Bei einem Exponenten außerhalb von −16384 bis 16384 zeigt die Ausgabe
Mantisse und Zweierpotenz, um die Textmenge zu begrenzen. Die endgültige
kurze Ausgabe bleibt offen.

## Texte und Sammlungen

`Str` enthält UTF-8. `Char` bezeichnet ein einzelnes Zeichen. Ein mit `f` eingeleiteter Text setzt Ausdrücke in geschweiften Klammern ein. Dreifache Anführungszeichen erhalten Zeilenumbrüche und Einrückung.

```phos
def main():
    scores Map[Str, Int] := {"Mira": 95, "Ada": 70}
    for name, points in scores:
        print(f"{name}: {points}")
    prices := [5, 12, 20]
    total := 0
    for price in prices:
        total += price
    print(total)
```

Die aktuelle Map-Implementierung durchläuft die Schlüssel in sortierter Reihenfolge. Eine leere Liste braucht bei fehlendem Typkontext eine Angabe wie `names List[Str] := []`. Das Durchlaufen einer Liste leiht sie gewöhnlich aus. `for price in prices!take:` übernimmt die Liste und verbraucht sie.

## Indizes und Ansichten

```phos
def set_value(items Slice[Int]!mut, index Int):
    if index in 0..len(items):
        items[index] = 7

def main():
    buffer := [1, 2, 3, 4]
    set_value(buffer[1..3]!mut, 0)
    view Slice[Int] := buffer[0..=2]
    print(len(view), view[1])
```

Eine Ansicht `Slice[Item]` leiht einen Bereich der Liste ohne Kopie aus. `1..3` umfasst die ursprünglichen Indizes 1 und 2. Die Ansicht beginnt wieder bei null. Der Schreibzugriff auf Index 0 ändert deshalb den ursprünglichen Index 1. `0..=2` umfasst drei Elemente.

Bei bekannter Länge kann ein konstanter Index direkt geprüft werden. Der Test `index in 0..len(items)` weist nach, dass der Zugriff im Zweig zulässig ist. Der Nachweis bezieht sich auf genau diesen Index und diese Sammlung. Änderungen können ihn aufheben. Ungültige dynamische Grenzen eines Ausschnitts lösen beim Erzeugen der Ansicht einen Laufzeitfehler aus.

Dieselbe Prüfung gilt für Projektcode, externe Pakete und die Stdlib. Sie
unterscheidet auch verschachtelte Felder. Wer `index in 0..len(state.items)`
prüft, darf danach `state.items[index]` lesen. Für `state.other[index]`
braucht es einen eigenen Nachweis.

Ein Nachweis gilt auch rechts von `and` und nach einem vorzeitigen `return`
im Gegenfall. Eine mit `count := len(items)` gespeicherte Länge kann als
Obergrenze dienen. Änderungen am Index, an der Sammlung oder am zugehörigen
Objekt können den Nachweis aufheben. Das gilt auch bei Übergabe mit `!mut`
oder `!take`. Eine `while`-Schleife prüft ihre Bedingung vor jedem Durchlauf.
Bei `for index in 0..len(items)` wird die Grenze nur einmal bestimmt.

## Schleifen und Auswahl

`for step in 0..10:` durchläuft die Zahlen 0 bis 9. Bei `0..=10` kommt 10 hinzu. Ein Gleitkommabereich ist keine zulässige Folge für `for`. `while` prüft die Bedingung vor jedem Durchlauf. `continue` wechselt zur nächsten Iteration, `break` beendet die Schleife.

```phos
def category(score Int) -> Str:
    return match:
        score >= 90: "hoch"
        score >= 60: "mittel"
        _: "niedrig"

def main():
    print(category(75))
```

`match:` prüft Bedingungen von oben nach unten. Der erste Treffer entscheidet. Als Ausdruck braucht diese Form den abschließenden Auffangarm `_:`. Als Anweisung darf sie ohne Treffer enden. Bei `if` mit beliebig vielen `elseif`-Zweigen braucht die Ausdrucksform ein abschließendes `else`. Die wertliefernden Zweige müssen denselben Ergebnistyp haben. Das [Muster-Matching auf Varianten](05-types.md) verwendet `match wert:`.
