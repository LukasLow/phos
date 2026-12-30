# 16 — Typisierte Objektblöcke

Ein Objektblock erzeugt oder ändert einen Wert eines [Verbundtyps](05-types.md). Der Compiler verwendet die deklarierten Feldtypen und Methodensignaturen, um jeden Eintrag zu prüfen.

## Pflichtfelder, Standardwerte und Methoden

```phos
type Button all:
    label Str
    width Int = 120
    disabled Bool = false
    icon Str?

def Button.disable(self!mut):
    self.disabled = true

def main():
    width := 240
    normal := Button(label="Öffnen")
    save := Button("Speichern"):
        width = width
        disable()
    print(normal.width, normal.icon)
    print(save.label, save.width, save.disabled)
```

`label` ist ein Pflichtfeld. `width` und `disabled` haben Standardwerte. `icon` ist [optional](04-optionals.md) und erhält ohne Angabe `None`. Ein Konstruktor akzeptiert Positionsargumente in der Reihenfolge der Felder, benannte Argumente und einen anschließenden Block.

Bei `width = width` bezeichnet die linke Seite das Feld des aktuellen Objekts, die rechte Seite den sichtbaren lokalen Namen. `disable()` ruft die Methode auf dem gerade erzeugten Objekt auf. Ein solcher Aufruf setzt voraus, dass alle Pflichtfelder auf dem bisherigen Pfad belegt sind.

Positionsargumente, benannte Argumente und Einträge im Block zählen zur selben Initialisierung. Jede explizite Belegung darf auf einem Ausführungspfad nur einmal vorkommen. Ein Standardwert lässt sich dabei einmal durch eine ausdrückliche Angabe ersetzen.

## Verschachtelte Werte und Bedingungen

```phos
type Retry all:
    attempts Int
    delay Int

type Client all:
    name Str
    retry Retry

def main():
    local := true
    client := Client:
        if local:
            name = "Test"
        else:
            name = "Dienst"
        retry:
            attempts = 2
            delay = 500
    client!with:
        retry:
            attempts = 3
    print(client.name, client.retry.attempts, client.retry.delay)
```

Der Compiler kennt den Typ von `retry` aus der Felddeklaration. Im eingerückten Unterblock beziehen sich Feldnamen und Methoden auf den inneren Wert.

Für bedingte Einträge eignen sich `if` mit optionalem `else` und ein flaches `match:`. Bei `match:` wird nur der erste zutreffende Zweig ausgeführt. `_:` deckt den Rest ab. Ein Zweig kann eine einzelne Anweisung auf derselben Zeile oder einen eingerückten Block enthalten.

Die Prüfung der Pflichtfelder berücksichtigt alle möglichen Pfade. Ohne `else` oder Auffangarm bleibt ein möglicher Pfad ohne Zuweisung. Ein Feld, das bisher nur in einem Zweig gesetzt wurde, darf auch nicht einfach nach der Verzweigung noch einmal belegt werden. Auf mindestens einem Pfad entstünde eine Doppelbelegung.

## Bestehende Werte mit !with ändern

`client!with:` verändert das vorhandene Objekt. Bei verschachtelten Feldern bleiben nicht erwähnte Werte erhalten. Im Beispiel ändert sich nur `attempts`, die Verzögerung bleibt `500`. Ein solcher Block verlangt [Schreibzugriff](02-ownership.md). Eine feste Bindung und eine lesende Ausleihe erlauben ihn nicht.

Ein Aufruf mit `?` kann einen Fehler weiterreichen. Bei `!with` bleiben bis dahin erfolgte Änderungen bestehen. Beim Abbruch einer Neukonstruktion gibt Phos die bereits erzeugten Ressourcen frei.

## Typisierte Blockargumente

```phos
type Group all:
    count Int = 0

def Group.add(self!mut):
    self.count += 1

def Group.include(self!mut, other Group):
    self.count += other.count

def Group.more(self) -> Group:
    return Group(self.count + 1)

def main():
    group := Group:
        include:
            add()
            add()
        add()
    larger := group
        .more()
        .more()
    print(group.count, larger.count)
```

Der Block unter `include` erzeugt einen Wert des Parametertyps `Group`. `include` erhält ihn als letztes Argument. Methoden mit weiteren Parametern können diese vor dem Doppelpunkt in Klammern angeben. Ein Blockargument lässt sich wie jeder andere Wert dieses Typs auch separat erzeugen und einer Methode übergeben.

Ein Name mit Unterblock muss eindeutig ein Feld oder eine Methode mit passendem Blockargument bezeichnen. Für Erweiterungsmethoden gelten dieselben Regeln zur Sichtbarkeit und zu Namenskollisionen wie für gewöhnliche Methodenaufrufe.

Die Zeilen mit führendem Punkt setzen den vorigen Ausdruck fort. Jedes `.more()` verwendet den Rückgabewert des vorigen Aufrufs. Deshalb bleibt der Zähler von `group` bei 3 und der neue Zähler erreicht 5.

## Benannte Funktionen als Werte

```phos
type Button all:
    label Str
    on_click def()?

def save_document():
    print("gespeichert")

def main():
    save := Button:
        label = "Speichern"
        on_click = save_document
    match save.on_click:
        Some(callback): callback()
        None: print("keine Aktion")
```

Der Funktionsname ohne Klammern übergibt die Funktion selbst. Für ein optionales Funktionsfeld genügt die unmittelbare Zuweisung. `callback()` ruft die gespeicherte Funktion auf.

Eine eigene Bezeichnung wie `type Handler def(Request) -> Response` kann dieselbe Signatur an mehreren Stellen verwenden. Parameterzahl, Parametertypen und Rückgabetyp müssen passen. Der Funktionswert speichert keine eingefangenen lokalen Variablen. Ein Vergleich zweier Funktionswerte mit `==` oder `!=` ist unzulässig. Das gilt auch für Strukturen mit solchen Feldern. Bei einem optionalen Funktionsfeld kann auf `None` geprüft werden.
