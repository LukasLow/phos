# 01 — Namen, Bindungen und Zuweisungen

`:=` führt eine Bindung im aktuellen Block ein. `=` weist einer bestehenden Bindung oder einem Feld einen neuen Wert zu. Das verhindert, dass ein Tippfehler beim Zuweisen versehentlich einen zweiten Namen anlegt.

```phos
LIMIT := 5

def main():
    total := 0
    for step in 0..LIMIT:
        total += step
    label := "klein"
    if total >= 10:
        label = "groß"
    print(total, label)
```

Die Schleife addiert die Zahlen von 0 bis 4. Das Ergebnis ist `10 groß`. `step` gilt nur in der Schleife. `total` und `label` bleiben bis zum Ende von `main` sichtbar.

## Schreibweise und Gültigkeit

| Schreibweise | Verwendung |
|---|---|
| `max_users` | Variable, Parameter, Feld oder Funktion |
| `MAX_USERS` | Feste Bindung |
| `HttpServer` | Typname oder Variante |

Ein einzelner Buchstabe reicht für einen selbst gewählten Namen nicht aus. Das gilt auch für Schleifenvariablen und Typparameter. Verwende etwa `index` und `[Item]`. Der Platzhalter `_` verwirft ein Ergebnis. Ein führender Unterstrich wie in `_unused` unterdrückt die Warnung für einen unbenutzten Namen.

Solange eine Bindung sichtbar ist, lehnt Phos ein weiteres `:=` für denselben Namen ab. Das schließt Parameter und Bindungen äußerer Blöcke ein. Zwei getrennte Zweige eines `if` dürfen dagegen jeweils eine eigene lokale Bindung desselben Namens anlegen.

## Typ und Änderung

Bei `count := 0` genügt der Anfangswert. Eine Typangabe steht zwischen Name und `:=`, etwa `small U8 := 0` oder `names List[Str] := []`. Eine spätere Zuweisung behält den Typ. `small U8 = 5` ist deshalb ungültig.

`+=`, `-=` und `*=` ändern den bisherigen Wert. Für die Division gelten die [Regeln für Zahlen](06-data-types.md). Eine Zuweisung steht als eigene Anweisung. In einer Bedingung prüft `==` die Gleichheit.

```phos
type Account all:
    balance Int

def credit(account Account!mut, amount Int):
    account.balance += amount

def main():
    account := Account(balance=10)
    credit(account!mut, 5)
    print(account.balance)
```

Das Gleichheitszeichen in `balance=10` ordnet ein benanntes Argument zu. Positionsargumente gehen benannten Argumenten voraus. Jeder Parameter darf nur einmal belegt sein. `->` kennzeichnet den Rückgabetyp einer Funktion.

## Feste Bindungen und Besitz

Auf Modulebene sind feste Werte wie `LIMIT := 5` und `MAX_SIZE := 1024 * 64` erlaubt. Der Compiler muss sie beim Übersetzen bestimmen können. Veränderbare globale Variablen und gewöhnliche Funktionsaufrufe beim Laden eines Moduls sind unzulässig.

Innerhalb einer Funktion darf eine feste Bindung einen zur Laufzeit ermittelten Wert erhalten. Ihre Felder lassen sich danach ebenfalls nicht ändern. Sie kann gelesen, bei Kopierbarkeit kopiert, verschoben oder freigegeben werden. Ein Aufruf über `!mut` ist ausgeschlossen.

Kleinschreibung erlaubt eine Änderung nur im Rahmen der [Besitzregeln](02-ownership.md). Wer einen Parameter lediglich zum Lesen ausgeliehen hat, darf dessen Felder nicht ändern. Ein eigener Wert darf neu zugewiesen werden.
