# 06 — Zahlen, Texte, Sammlungen und Kontrollfluss

## Zahlentypen

| Familie | Typen |
|---|---|
| Ganze Zahlen mit Vorzeichen | `I8`, `I16`, `I32`, `I64`, `I128`, `I256`, `I512`, `I1024`, `I2048`, `I4096` |
| Ganze Zahlen ohne Vorzeichen | `U8`, `U16`, `U32`, `U64`, `U128`, `U256`, `U512`, `U1024`, `U2048`, `U4096` |
| Ganze Zahlen mit dynamischer Bitbreite | `BigInt` |
| Exakte Brüche | `Rational` |
| Plattformabhängige Größe | `Usize` |
| Gleitkommazahlen | `F32`, `F64`, `F128`, `F256`, `F512`, `F1024`, `F2048`, `F4096` |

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

Bitweise Operationen verwenden `&`, `|`, `^`, `<<` und `>>`. Eine Verschiebung verlangt einen Abstand von null bis zur Bitbreite minus eins. Ein erkennbar ungültiges ganzzahliges Abstandsliteral wird bei eindeutig bekannter nativer Bitbreite bereits beim Prüfen des Funktionskörpers abgelehnt, auch bei unbenutzten Funktionen. Explizite Bindungen, Zuweisungen an explizit typisierte lokale Namen und direkte skalare Rückgabewerte können den Typ eines Zahlenausdrucks vorgeben; aus Feldzuweisungen im Objektblock wird die Bitbreite nicht abgeleitet. Auch ein sicher als freie nichtgenerische Phos-Funktion im selben Modul aufgelöster Aufruf gibt für einen positional übergebenen Literalausdruck die explizite native Bitbreite seines nicht mit einem Attachment versehenen Parameters vor. Aufrufe über Funktionswerte, Module, Methoden und implizite Objekt-Empfänger liefern hier keinen zusätzlichen Typkontext. Die Rückgabebreite eines Funktionsaufrufs wird dabei nicht als Bitbreite seines später verschobenen Ergebnisses angenommen. Ist der Typ oder die Auswertung des Abstands nicht vollständig bekannt, bleibt die Laufzeitprüfung aktiv. Explizit typisierte lokale List-/Map-Literale, direkt positional übergebene List-/Map-Literale an eindeutig aufgelöste freie nichtgenerische lokale Phos-Funktionen mit explizitem Parameter ohne Attachment und direkt zurückgegebene List-/Map-Literale in gewöhnlichen freien nichtgenerischen Funktionen mit besessenem Rückgabetyp geben die native Bitbreite passender Literal-Elemente, Schlüssel und Werte vor, auch bei direkt geschachtelten passenden Literalformen. Eine direkte Zuweisung an einen zuvor explizit typisierten, veränderlichen lokalen List-/Map-Wert mit passendem eigenem Literal als Initialisierung erhält denselben Literal-Kontext; Parameter, geliehene oder aufrufbasierte Initialisierung und Projektionsziele erhalten ihn nicht. Eine gewöhnliche explizit mit einem nativen skalaren Optionaltyp (etwa `U8?`) annotierte lokale Bindung eines reinen ganzzahligen Literalausdrucks erhält beim impliziten Verpacken in `Some` die Bitbreite des enthaltenen Werts. Explizite Konstruktoraufrufe und Optional-Zuweisungen, -Rückgaben oder -Argumente erhalten hier keinen zusätzlichen Kontext. Es wird keine Bitbreite aus undurchsichtigen Ausdrücken, Aliasnamen, generischen oder geliehenen Rückgaben, anderen Wrappern oder geschachtelten Rückgabe-Anweisungen abgeleitet. Der Abstand bestimmt nicht den Typ des verschobenen Wertes. `||` trennt im Funktionskopf Erfolgs- und Fehlertyp. Am Aufruf leitet es einen [Ersatzwert oder eine Fehlerbehandlung](03-errors.md) ein.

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
`U128` muss der Zieltyp aus dem Kontext hervorgehen. Bereits typisierte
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

### Breite binäre Gleitkommazahlen

Ab `F128` bezeichnet die Breite den gesamten Wert einschließlich
Vorzeichen und Exponent. Die Feldgrößen folgen IEEE 754-2019, Tabelle 3.5.

| Typ | Exponentenbits | Signifikante Bits bei normalen Werten |
|---|---:|---:|
| F128 | 15 | 113 |
| F256 | 19 | 237 |
| F512 | 23 | 489 |
| F1024 | 27 | 997 |
| F2048 | 31 | 2017 |
| F4096 | 35 | 4061 |

```phos
def main():
    before F256 := 9007199254740992.25
    after F256 := 9007199254740993.25
    print(after - before)
```

Die Ausgabe ist `1`. Ziffern aus dem Quelltext werden direkt auf das
Zielformat gerundet. Bei `+`, `-`, `*` und `/` wird jeder Schritt auf den
nächsten darstellbaren Wert gerundet, bei Gleichstand zur geraden letzten
Binärstelle. Ein typisierter Operand bestimmt die Breite für untypisierte
Literale. Bereits typisierte Operanden müssen dieselbe Breite haben.
Vergleiche, Negation, Ausleihen und `!copy` sind unterstützt. Eine
Modulkonstante benötigt ein typisiertes Zahlenliteral.

Die breiten Typen enthalten endliche Werte einschließlich subnormaler
Zahlen und einer gemeinsamen Null. Überlauf und Division durch null sind
Fehler. Es gibt weder Unendlichkeiten noch NaN. Die Ausgabe zeigt den
gespeicherten Wert exakt. Übersteigt der Betrag des binären Exponenten
der ganzzahligen Mantisse 16384, erscheint der Wert als Mantisse mal
Zweierpotenz. Für exakte Dezimalbrüche eignet sich `Rational`.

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

### Rational

`Rational` stellt exakte Brüche mit einem vorzeichenbehafteten Zähler und einem
positiven Nenner dar. Beide sind dynamisch große ganze Zahlen. Im
`Rational`-Kontext übernimmt der Compiler Dezimalstellen direkt aus dem Quelltext.
So ist `0.1` exakt ein Zehntel. Bereits typisierte Gleitkommazahlen werden
nicht automatisch umgewandelt.

```phos
THIRD Rational := 1 / 3

def main():
    mixed Rational := 24 + 1 / 3
    total Rational := 0.1 + 0.2
    print(mixed, THIRD * 3, total == 0.3)
    print(1 / 2)
```

Die Ausgabe ist `73/3 1 true` und in der zweiten Zeile `0.5`. Ohne
`Rational`-Kontext behält `/` seine bisherige Bedeutung. Auf Modulebene sind
Ganzzahl- und Dezimalliterale sowie Quotienten zweier Ganzzahlliterale erlaubt.

`+`, `-`, `*` und `/` rechnen exakt. Division durch null ist ein Fehler.
Ganzzahldivision, Rest und Bitoperationen sind für Brüche unzulässig. Vergleiche
und Map-Schlüssel richten sich nach dem Wert, sodass `2/6` und `1/3` denselben
Schlüssel bezeichnen. Die Ausgabe kürzt vollständig und lässt den Nenner 1 weg.
Wie bei `BigInt` erzeugt `!copy` eine unabhängige Kopie.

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
