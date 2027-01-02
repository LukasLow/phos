# Phos für Menschen und Coding-Agenten

## Im Projekt beginnen

Lies die Projektregeln und suche von der betroffenen Datei aus aufwärts
nach `phos.toml`. Darin stehen Projektname, Abhängigkeiten und Build-Ziele.
Eine einzelne `.phos`-Datei lässt sich auch ohne Manifest prüfen und ausführen.
Wähle die Datei mit `def main():` als Einstieg. Prüfe vor Änderungen mit
`phos check ./main.phos`, welche Fehler bereits vorliegen.

Für ein neues Projekt genügen drei Schritte.

```sh
phos init meinproj
cd meinproj
phos run ./main.phos
```

Die Ausgabe ist `Hello World`. Ersetze den Inhalt von `main.phos` durch
dieses Programm und starte es erneut. Nun erscheint `42`.

```phos
def main():
    wert := 6 * 7
    print(wert)
```

Vier Leerzeichen rücken den Funktionskörper ein. Mit `:=` bindest du einen
Wert an einen Namen. `print` schreibt eine Zeile auf die Konsole.

### Funktionen und Schleifen

Dieses vollständige Beispiel summiert die positiven Elemente einer Liste.

```phos
def sum_positive(items List[Int]) -> Int:
    total := 0
    for item in items:
        if item > 0:
            total += item
    return total

def main():
    values := [-2, 3, 0, 4]
    print(sum_positive(values))

test "positive Werte":
    empty List[Int] := []
    assert sum_positive(empty) == 0
    assert sum_positive([-2, 3, 0, 4]) == 7
```

Der Listenparameter wird standardmäßig lesend ausgeliehen; der Aufrufer
behält den Wert. `total += item` ist eine Zuweisung an die bestehende
Bindung, wie `total = total + item`. `List[Int]` bezeichnet eine Liste von
64-Bit-Ganzzahlen mit Vorzeichen.

Speichere das Beispiel als `main.phos`. `phos check ./main.phos` prüft es,
`phos run ./main.phos` gibt `7` aus. Führe die Tests mit
`phos test ./main.phos -p dev` und `phos test ./main.phos -p prod` aus.

## Ein vorhandenes Projekt verstehen

- `phos mod list` zeigt die direkten Abhängigkeiten. Mit `phos mod graph`
  verfolgst du die aktiven Importe vom Einstieg aus. `phos mod get` ändert
  Manifest und Lockfile. Zum Nachschlagen reicht die lokale API.
- Mit `phos api search --kind module` findest du dokumentierte Module.
  `phos api docs .main` zeigt den Modulüberblick und die öffentlichen Namen.
- Mit `phos api search double` findest du passende Namen und Beschreibungen.
  Mit `phos api docs .main:double` fragst du die einzelne Funktion ab.
  In Bash und Zsh erhält `phos api docs '"meinproj":main'` die doppelten
  Anführungszeichen um den Projektnamen.
- Nach `import .gruss` rufst du `gruss:hallo()` auf. Nach
  `from .gruss import hallo` genügt `hallo()`. Felder, Methoden und
  Varianten behalten den Punkt, etwa `user.name`, `names.len()` und
  `Color.Red`. Für Unterordner ist `__init__.phos` der Moduleinstieg.

## Erfolg und Fehler zurückgeben

```phos
def checked(count Int) -> Int || Str:
    if count < 0:
        fail "negative"
    return count

def main():
    value := checked(-1) || match:
        "negative": 0
        _: 1
    print(value)
```

Links von `||` steht der Typ für `return`, rechts der Typ für `fail`.
`fail` ist wie `return` als Schlüsselwort reserviert.
Mehrere Ursachen bündelst du in einem `one`-Typ mit `from`. Am Aufruf
reicht `checked(count)?` einen Fehler weiter. `checked(count) || 0` setzt
einen Ersatzwert ein. Mit `|| match failure:` kannst du den Fehler im
Arm als `failure` verwenden. Bei `|| match:` entfällt diese Bindung.
Die bisherige Signatur `-> Result[Int, Str]` mit `return Err(...)` bleibt gültig.

## Änderungen prüfen

1. Prüfe die erste Diagnose an der genannten Quellzeile. Bei Importproblemen
   hilft `phos lint --fix --dry-run ./main.phos`. Korrigiere gezielt, denn
   der Punkt vor einem relativen Import muss erhalten bleiben.
2. Führe `phos fmt --check ./main.phos` und den ursprünglichen Prüfaufruf aus.
   Im Projekt zeigt `phos emit ./main.phos` das generierte Rust. Ändere die
   Phos-Quelle und lasse den generierten Code und den Cache unangetastet.
3. Wähle mit `phos test --list` passende Fälle aus und prüfe auch den
   Fehlerfall. Führe nur vertrauenswürdige Projekte aus. Programme und
   Tests können auf Dateien und Dienste des aufrufenden Nutzers zugreifen.
4. Bei Änderungen am Build prüfe zusätzlich `phos build ./main.phos -p prod`.
   Halte ausgeführte Befehle, Ergebnisse und offene Prüfungen fest.

## Vertiefen

`phos skill types` zeigt die Grundtypen. `phos skill modules` erklärt
Importpfade und `phos skill packages` die Paketauflösung.
`phos skill api contracts` zeigt einen dokumentierten Vertrag mit Tests.
Mit `phos skill --list` erhältst du alle Themen und Befehle offline.
