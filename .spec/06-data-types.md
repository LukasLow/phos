# 06 — Zahlen, Texte, Sammlungen und Kontrollfluss

## Zahlentypen

| Familie | Typen |
|---|---|
| Ganze Zahlen mit Vorzeichen | `I8`, `I16`, `I32`, `I64`, `I128` |
| Ganze Zahlen ohne Vorzeichen | `U8`, `U16`, `U32`, `U64`, `U128` |
| Plattformabhängige Größe | `Usize` |
| Gleitkommazahlen | `F32`, `F64` |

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

### Lokale breite Ganzzahlwerte mit fester Bitbreite

`I256`, `U256`, `I512`, `U512`, `I1024`, `U1024`, `I2048`, `U2048`,
`I4096` und `U4096` sind eigenständige, nicht automatisch kopierende Werte. Der
begrenzte lokale Umfang erlaubt explizit typisierte Dezimalliterale
und direkte Ausgabe, einschließlich lokaler unveränderlicher `!read`-Aliase,
in gewöhnlichen freien parameterlosen Funktionen ohne Rückgabewert. Die Bindungen stehen auf der direkten Anweisungsebene; einfache
skalare Bindungen und Ausdrücke behalten dort die gewöhnliche Prüfung.

```phos
def main():
    wide U256 := 340282366920938463463374607431768211456
    signed I256 := -1
    print(wide, signed)
    view := wide!read
    print(view, wide!read)
```

Bei Bitbreite N ist der vorzeichenbehaftete Bereich −2^(N−1) bis
2^(N−1)−1, der vorzeichenlose Bereich 0 bis 2^N−1. Die Dezimaldarstellung
ist exakt; negative vorzeichenlose Literale
(auch −0) und Werte außerhalb des Bereichs sind Übersetzungsfehler. Ein
vorzeichenbehaftetes −0 ergibt 0. Ungetypte Literale oberhalb U128 sind nicht
zulässig. Im lokalen Literalmodus darf ein `!read`-Alias direkt ausgegeben,
erneut unveränderlich gelesen oder für den unten beschriebenen Vergleich
verwendet werden. In einem eigenständigen Modul mit ausschließlich flachen
freien Funktionen sind direkte positionale Aufrufe mit exakt gleichem breitem
Typ verfügbar. Sowohl `value U256` als auch `value U256!read` sind unveränderliche
Ausleihen. Alle Parameter einer solchen Signatur haben denselben breiten Typ;
weitere Funktionen im Modul sind parameterlos und ohne Rückgabewert. Eine
Rückgabe eines bekannten Bezeichners desselben Typs oder eines unmittelbar
typisierten Dezimalliterals als letzte Anweisung ist ein eigenständiger
Wert, der direkt in einer explizit typisierten lokalen Bindung aufgenommen wird. Das Modul darf
zunächst weder Importe enthalten noch selbst importiert werden, und enthält
keine weiteren Deklarations-, API-, Test- oder Kompilierzeitblöcke. Der Aufruf
verwendet bereits typisierte lokale Werte, unveränderliche Aliase oder direkte
positionale Dezimalliterale. Bei einem direkt benannten Aufruf wird jedes
Literal im exakten Parametertyp geprüft (auch bei einer später deklarierten
Funktion); der temporäre Wert wird für den Aufruf unveränderlich ausgeliehen.
Erlaubt sind ein einzelnes Literal mit optionalem Minus und keine benannten,
angehängten, geklammerten oder zusammengesetzten Literalargumente. Indirekte
Aufrufe und allgemeine Signaturen sind noch nicht verfügbar.

```phos
def identity(value U256!read) -> U256:
    return value

def main():
    original U256 := 340282366920938463463374607431768211456
    saved U256 := identity(original)
    direct U256 := identity(340282366920938463463374607431768211456)
    print(original, saved, direct)
```

Die sechs Vergleiche `==`, `!=`, `<`, `<=`, `>` und `>=` sind
in beiden flachen Modi über eine explizite lokale `Bool`-Bindung zweier
bereits typisierter gleichartiger Bezeichner verfügbar. Beide Werte werden
unveränderlich gelesen; auch bestehende `!read`-Aliase und Parameter dürfen
verglichen werden. Unterschiedliche Bitbreiten oder Vorzeichenarten,
ungetypte Ergebnisse, Literale als Vergleichsoperanden und verschachtelte
Vergleiche, Aufrufe oder Bedingungen sind hier nicht verfügbar.

```phos
def main():
    first I256 := -18446744073709551616
    second I256 := -18446744073709551615
    view := second!read
    lower Bool := first < view
    print(lower, first, second)
```

Addition, Subtraktion, Multiplikation, Ganzzahldivision (//) und Rest (%) zweier gleichartiger, bereits typisierter direkter
Bezeichner sind in beiden flachen Modi über eine neue explizit gleichartig
typisierte Bindung verfügbar. Die Operanden werden unveränderlich gelesen
und bleiben verfügbar; das Ergebnis ist ein eigenständiger Wert. Über- und
Unterlauf dynamischer Operationen beenden das Programm in Dev und Prod
mit einem Fehler. Die Negation eines direkten vorzeichenbehafteten Bezeichners
ist ebenso in einer expliziten gleichartigen Bindung verfügbar; das Negieren
des kleinsten vorzeichenbehafteten Wertes führt zum Überlauf. Vorzeichenlose
Negation ist nicht verfügbar. Ganzzahldivision schneidet Richtung null ab;
der Rest trägt das Vorzeichen des Dividenden. Nullteiler und der Fall
kleinster vorzeichenbehafteter Wert mit -1 führen bei Division und Rest
zu einem Laufzeitfehler. Literale als Operanden werden zunächst separat typisiert.

```phos
def main():
    first U256 := 18446744073709551615
    second U256 := 1
    view := second!read
    total U256 := first + view
    difference U256 := total - second
    print(total, difference, first, second)
```

Die bitweisen Operatoren &, | und ^ sind für direkte gleichartige
Bezeichner in expliziten gleichartigen Bindungen verfügbar. Vorzeichenbehaftete
Werte folgen dem logischen Zweierkomplement-Bitmuster der deklarierten Breite,
ohne daraus ein Speicherlayout oder eine ABI abzuleiten.

Direkte Verschiebungen << und >> verwenden einen vorher gebundenen
gleichartigen breiten Bezeichner links und ein ganzzahliges Abstandsliteral
oder eine vorher explizit mit Int, I8–I128, U8–U128 oder Usize typisierte
und durch ein direktes Ganzzahlliteral oder einen gewöhnlich geprüften
skalaren Ausdruck mit `+`, `-` oder `*` initialisierte lokale Variable rechts.
Dessen Blätter sind Ganzzahlliterale oder frühere nachweisbare lokale
Abstände desselben nativen Typs; ein direktes Übernehmen eines solchen
Abstands ist ebenfalls möglich. Die gewöhnlichen skalaren Überlaufprüfungen
bleiben bestehen.
Der Abstand muss nichtnegativ und kleiner als die deklarierte Bitbreite
sein; ungültige Literale werden früh abgelehnt, Variablen zur Laufzeit
geprüft, auch beim Verschieben von null. Links wird auf die deklarierte
Breite abgeschnitten, rechts wird bei vorzeichenbehafteten Werten das
Vorzeichen erweitert, sonst mit null aufgefüllt. Der Ergebniswert muss
direkt mit demselben breiten Typ gebunden werden. Aufruf-, inferierte oder
zusammengesetzte Abstände und weitere Ausdruckskontexte bleiben ausgeschlossen.

Weitere Besitz- und Zuweisungskontexte, Container, Kontrollfluss, Umwandlungen,
weitere Arithmetik, variable Breiten und Fremd-ABI sind für
diese Werte noch nicht verfügbar. Es gibt keine Zusage
über Speicherlayout oder automatische Skalarkonvertierung.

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
