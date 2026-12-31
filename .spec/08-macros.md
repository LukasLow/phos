# 08 — Templates, Registrierung und Einbettung

`templ` definiert eine Transformation, die der Compiler beim Übersetzen ausführt. `@` kennzeichnet den Aufruf. Der Compiler sammelt die Definitionen der Datei vor der Expansion. Deshalb ist die Reihenfolge von Definition und Aufruf im ersten Beispiel zulässig.

## Werte und Quelltext erzeugen

```phos
def main():
    label := "außen"
    @trace("Rechnung"):
        total := @const: 4 * 5
        print(label, total)

templ const:
    value := __body__.eval()
    __output__(value)

templ trace:
    __output__:
        label := __input__
        print(f"Start {label}")
        __body__
        print(f"Ende {label}")
```

`__input__` steht für den Inhalt der Aufrufklammern. Fehlen die Klammern, ist die Eingabe leer. `__body__` bezeichnet den Rest der Zeile nach dem Doppelpunkt, den eingerückten Block ohne gemeinsame Einrückung oder eine direkt folgende dekorierte Definition.

- `.raw` liest den jeweiligen Text.
- `.eval()` expandiert eingebettete Aufrufe und wertet einen konstanten Ausdruck aus. Laufzeitvariablen stehen dabei nicht zur Verfügung.
- `__output__(value)` erzeugt einen Wert. Der kleine Interpreter unterstützt Zeichenketten, Wahrheitswerte, geprüfte Ganzzahlarithmetik mit 64 Bit, Vergleiche, Bindungen und ein abschließendes `if` mit `else`. Jeder Pfad braucht genau eine Ausgabe derselben Form.
- `__output__:` setzt Quelltext ein. Im Ausgabeblock stehen `__input__` und `__body__` für den Code des Aufrufers. Danach greifen die gewöhnlichen Prüfungen des Compilers.

Die mittlere Ausgabe lautet `außen 20`. Der Compiler vergibt für lokale Bindungen und Schleifennamen im generierten Code eigene Namen. Das schließt Verwendungen in formatierten Zeichenketten ein. Eingesetzter Aufrufercode behält seine eigenen Bindungen. Eine allgemeine Zusicherung für sämtliche Namensräume wäre weitergehend als die aktuelle Implementierung.

## Dekorieren einer Definition

```phos
templ rename_fn:
    changed := __body__.rename(__input__.raw)
    __output__:
        changed

@rename_fn("greet")
def hello(name Str):
    print(name)

def main():
    greet("Ada")
```

Ohne Doppelpunkt übernimmt der Aufruf die direkt folgende Definition. `__body__.name` und `__body__.kind` liefern den Namen und das Schlüsselwort als Text. Die Listen `.params`, `.fields` und `.methods` stellen `.count` und den nullbasierten Zugriff `.at(0)` bereit. Bei einem Variantentyp enthält `.fields` die Varianten. `.rename(...)` ändert den Kopf der Definition. Verweise im Rumpf behalten ihre Schreibweise.

## Lokale Module

`import .tools` erlaubt einen qualifizierten Aufruf wie `@tools:trace("A"):`. Mit `from .tools import const` kann man `@const: 4 * 5` direkt aufrufen. Der Pfad verweist relativ zur Quelldatei auf `tools.phos` oder `tools/__init__.phos`. Mehrdeutige Pfade, konkurrierende Template-Namen und zyklische Importe sind Fehler. Siehe [Module](09-modules-stdlib.md).

## Einträge beim Übersetzen sammeln

```phos
templ record:
    __register__("labels", __input__.arg(0))
    __register__("labels", __body__.name)
    __output__:
        __body__

templ labels:
    __output__(__collected__("labels"))

def main():
    entries List[Str] := @labels()
    for entry in entries:
        print(entry)
    health()

@record("status")
def health():
    print("ok")
```

Die Ausgabe lautet zeilenweise `status`, `health` und `ok`. Der Aufruf von `@labels()` sieht bereits die Registrierung der späteren Definition.

1. Jede Übersetzung beginnt mit einer leeren Sammlung. Der Compiler expandiert das Einstiegsmodul und folgt lokalen Importen in Tiefensuche nach Importreihenfolge. Ein mehrfach erreichtes Modul zählt einmal. Wiederholte Registrierungen bleiben erhalten.
2. `__register__` hängt einen Wert an einen nichtleeren literalen Textschlüssel an. Allein der Import eines Templates führt seinen Rumpf noch nicht aus.
3. Der erste Durchlauf setzt für die Abfrage eine leere Liste ein. Danach expandiert der Compiler die abfragenden Module mit den vollständigen Listen erneut. Dabei bleibt die Sammlung unverändert.
4. Eine Abfrage verbraucht keine Einträge. Bei einem unbekannten Schlüssel entsteht eine leere Liste, die einen Typ am Ziel benötigen kann. Der erzeugte Listenausdruck geht in die Typprüfung und die Berechnung des Cache-Schlüssels ein.

`__input__.arg(0)` liest das erste Positionsargument. Zulässig sind einfache Namen sowie Text-, Bool- und Ganzzahlliterale. Fehlende Argumente und ungültige Indizes sind Übersetzungsfehler. Registriert werden können auch Konstruktoren mit benannten Feldern. Die dafür nötigen Namen müssen am Abfrageort sichtbar sein. `__body__.name` ist ein Text, keine aufrufbare Funktionsreferenz. Das [Beispiel mit mehreren Modulen](../examples/registry/main.phos) zeigt diese Unterscheidung.

## Dateien einbetten

`logo List[U8] := @embed("assets/logo.bin")` liest die angegebene Datei beim Übersetzen und ergibt eine eigene Byte-Liste. Voraussetzung ist ein direktes relatives Stringliteral zu einer regulären Datei unterhalb des Modulordners. Pfade über symbolische Links oder in übergeordnete Ordner werden abgewiesen. Pro Modul sind insgesamt 16 MiB erlaubt.

Der Inhalt der Datei fließt in den Cache-Schlüssel ein. Das fertige Programm muss die Quelldatei zur Laufzeit nicht erneut öffnen.

## Abgrenzung

Eine frei definierbare Grammatik für Aufrufköpfe, ein öffentlicher vollständiger Syntaxbaum und automatisch aufgelöste Funktionsreferenzen über Modulgrenzen sind mögliche Erweiterungen. Die hier beschriebene Syntax setzt keine dieser Erweiterungen voraus.
