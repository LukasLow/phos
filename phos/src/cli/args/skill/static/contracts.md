# API-Verträge und ausführbare Tests

Ein optionaler `api def`-Block verbindet die öffentliche Signatur einer
Funktion mit ihrer Dokumentation und ihren Tests. Speichere dieses Beispiel
im Projekt als `main.phos`.

```phos
api module:
    docs:
        summary "Ganze Zahlen verdoppeln und verdreifachen."
        see:
            .main:double
            .main:triple

api def double:
    version "0.0.1"
    input:
        value Int
    output Int
    errors None
    permission None

    docs:
        summary "Verdoppelt eine ganze Zahl."
        description """Multipliziert den Wert mit zwei.
Negative Werte bleiben negativ."""
        example:
            print(double(21))
        see:
            .main:triple

    test "positive Zahl":
        assert double(3) == 6

def double(value Int) -> Int:
    return value * 2

def triple(value Int) -> Int:
    return value * 3

test "Ausgabe":
    print(double(5))
    assert stdout() == "10\n"
```

`phos api docs .main:double` zeigt den Vertrag an. Mit `phos test main.phos`
laufen genau zwei Tests, auch ohne Funktion `main`. Ändere die erste
Erwartung zu `== 7`. Dann meldet Phos die fehlgeschlagene Assertion,
führt den zweiten Test noch aus und endet mit Code 1.

## Ein Modul dokumentieren

`phos api docs .main` zeigt zuerst den Überblick aus `api module:`.
Verwende ihn für das Zusammenspiel der Funktionen, gemeinsame Typen,
Grenzen und Fehlerfälle. Bei einem Ordnermodul steht der Block in
`__init__.phos`. Jede Moduldatei darf einen solchen Block mit genau einem
`docs:` enthalten. Die vier Pflichtfelder eines Funktionsvertrags entfallen.

`phos api search verdreifachen --kind module` durchsucht die Modultexte.
`phos api docs .main:double` beschränkt die Ausgabe auf die Funktion.
Ein neuer Modultext verändert weder Exporte noch das Ergebnis von `phos api diff`.

## Dokumentation oder Test?

In `docs:` hält `summary` die Kernaussage in einer Zeile fest. Für eine
längere Erklärung verwende `description` und bei mehreren Zeilen drei
doppelte Anführungszeichen. Definiere die Beschreibung nur einmal.
Unter `see:` steht pro Zeile ein Importpfad. Verweise müssen eindeutig sein.

Ein `example:` enthält gewöhnliche Phos-Anweisungen. Der Parser prüft die
Syntax. Das Beispiel wird weder ausgeführt noch als Test registriert.
Beschreibe mehrere Anwendungsfälle mit eigenen `example:`-Blöcken.
Wenn ein Verhalten überprüfbar bleiben soll, schreibe einen benannten
`test` mit einer booleschen `assert`-Bedingung. `stdout()` liest die bisherige
UTF-8-Ausgabe des Tests, ohne sie zu löschen.

## Die vier Pflichtfelder für Funktionen und Templates

- `version "0.0.1"` benennt den Stand der Zusage.
- `input None` steht für keine Parameter. Sonst folgt auf `input:` ein
  Parameter pro Zeile, etwa `items List[Item]!mut`.
- `output None` steht für eine Funktion ohne Rückgabewert.
- `errors None` lässt den Ausgabetyp unverändert. `output Int` und
  `errors Str` verlangen zusammen `-> Int || Str` oder `-> Result[Int, Str]`.

Eine aktive `api def` braucht genau eine lokale Definition. Phos prüft
Parameternamen, Reihenfolge, Typen, Generics und Ownership. Das gilt auch
für `def!rs` und `def!c`. Bei `api def User.adult:` steht `self` oder
`self!mut` als erste Zeile unter `input:`. Typparameter stehen wie bei
`api def first[Item Clone]:` direkt hinter dem Namen.

## Berechtigungen und Templates

`permission None` oder ein Block `permission:` mit einem Eintrag pro Zeile
dokumentiert Zugriffe. Zulässig sind `stdout`, `stderr`, `cli:args`,
`network`, `env:read`, `ffi:c`, `ffi:rs`, `fs:read`, `fs:write` und `os:exec`.
Die Deklaration vergibt keine Rechte und prüft keine Aufrufketten.

Für `api templ name:` gelten dieselben Pflichtfelder und dieselbe
`docs:`-Syntax. Als Berechtigungen kommen `build:templ`, `build:def`,
`fs:read`, `fs:write` und `os:exec` infrage. Phos prüft die lokale
Template-Definition. Templates haben keinen typisierten Kopf. Ein- und
Ausgabe beschreiben die Erwartung. Tests können die Expansion prüfen.

## Änderungen dokumentieren

`deprecated` nimmt einen Hinweistext an. Für eine bereits entfernte API
ergänze die vollständige alte Deklaration um `removed "0.0.2"` und
`migration "Verwende twice."`. Ein historischer Block braucht keine
Definition. Seine Tests laufen nicht. `phos skill api diff` erklärt den
Vergleich zweier Stände. Mit `phos skill test` erfährst du, wie du
Tests auswählst und ihre Laufzeiten misst.
