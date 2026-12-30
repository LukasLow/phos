# 07 — Nebenläufigkeit mit start und wait

Ein gewöhnlicher Funktionsaufruf wartet auf sein Ergebnis. Wer mehrere unabhängige Arbeiten nebenläufig ausführen möchte, fasst sie mit `wait:` oder `start:` zusammen. Die Schlüsselwörter sind reserviert. Funktionen brauchen dafür keine besondere Signatur.

## wait sammelt Ergebnisse

```phos
def square(value Int) -> Int:
    return value * value

def main():
    number := 5
    wait:
        left Int := square(number)
        right := square(number + 1)
    print(left, right)
```

Beide Aufgaben dürfen `number` lesen. Die Funktion wartet am Ende des Blocks auf alle Aufgaben. Erst danach stehen `left` und `right` im umgebenden Block zur Verfügung. Die Ausgabe ist `25 36`, unabhängig davon, welche Rechnung zuerst fertig ist.

Keine Zeile im Block darf eine Ergebnisbindung einer anderen Zeile voraussetzen. Das gilt auch für Vorwärtsverweise. Für eine abhängige Rechnung wie `total := left + right` ist die richtige Stelle hinter dem Block.

## start überlappt Arbeit mit der Fortsetzung

```phos
def announce(label Str):
    print(label)

def launch():
    message := "fertig"
    start:
        announce(message)

def main():
    launch()
    print("zurück")
```

Nach dem Block darf die Funktion weiterarbeiten. Spätestens vor ihrer Rückkehr wartet sie auf die von ihr gestarteten Aufgaben. Das Beispiel gibt daher zuerst `fertig` und dann `zurück` aus. Eine zusätzliche Ausgabe innerhalb von `launch` direkt nach dem Block könnte dagegen vor oder nach `fertig` erscheinen. Die Zugehörigkeit zur Funktion gilt auch bei Starts in Schleifen und bedingten Zweigen.

## Regeln für Aufgaben

- Jede Zeile enthält genau eine Aufgabe. Mehrzeilige Abläufe gehören in eine aufgerufene Funktion.
- `start` erlaubt keine Ergebnisbindungen. In `wait` darf ein neuer Name keinen schon sichtbaren Namen verdecken.
- Gemeinsame Eingaben sind lesend verfügbar. Zuweisungen, schreibende Ausleihen, Besitzübergaben und Freigaben gemeinsamer Werte sind in den Aufgaben ausgeschlossen. Siehe [Besitz und Ausleihen](02-ownership.md).
- Ausführungsreihenfolge und Zeitpunkt von Seiteneffekten verschiedener Aufgaben sind nicht festgelegt. Wer eine Reihenfolge braucht, schreibt die betreffenden Aufrufe nacheinander.

## Fehler und Abbruch

```phos
def read_value(ok Bool) -> Result[Int, Str]:
    if not ok:
        return Err("fehlt")
    return 42

def read_pair() -> Result[Int, Str]:
    wait:
        first := read_value(true)?
        second := read_value(false)?
    return first + second

def main():
    total := read_pair() || -1
    print(total)
```

Ein weitergereichter Fehler beendet den erfolgreichen Ablauf der Gruppe. Die Laufzeit signalisiert den anderen Aufgaben den Abbruch und wartet auf ihre Beendigung. Das Beispiel liefert über den [Ersatzwert](03-errors.md) `-1`. Auch bei einer vorzeitigen Rückgabe bleiben die Aufräumregeln für lokale Werte erhalten.

Der Abbruch ist kooperativ. Ein blockierender Fremdaufruf kann weiterhin Zeit benötigen. Das aktuelle Rust-Backend verwendet Threads mit begrenzter Lebensdauer. Die Sprache garantiert weder eine bestimmte Anzahl gleichzeitig laufender Threads noch das sofortige Unterbrechen beliebiger Arbeit.
