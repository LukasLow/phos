# 04 — Optionale Werte

`Str?` erlaubt einen Text oder `None`. Ein leeres `Str` bleibt ein vorhandener Text. Das Fragezeichen ist Bestandteil des Typs. In einem Verbundtyp darf ein optionales Feld ohne eigenen Standardwert beim Erzeugen fehlen. Sein Anfangswert ist dann `None`.

```phos
type Profile all:
    name Str
    nickname Str?

def label(profile Profile) -> Str:
    if profile.nickname == None:
        return profile.name!copy
    return profile.nickname!copy

def main():
    first := Profile(name="Lukas")
    second := Profile(name="Lukas", nickname="Luki")
    print(label(first), label(second))
    display := first.nickname || first.name
    print(display)
```

`label` liefert im ersten Fall den Namen und im zweiten den Spitznamen. Der frühe Rücksprung stellt sicher, dass `profile.nickname` in der letzten Zeile von `label` vorhanden ist. Die Kopie gibt dem Aufrufer einen eigenen Text.

## Werte eingrenzen

Nach `if value != None:` kennt der Compiler im erfolgreichen Zweig den inneren Typ von `value`. Diese Eingrenzung funktioniert auch auf Feldern. Ein Schreibzugriff auf das Feld, die Übergabe des Objekts mit `!mut` oder eine mutierende Methode kann den Nachweis ungültig machen. Vor dem nächsten Zugriff muss der Code dann erneut prüfen, ob der Wert vorhanden ist.

`if name := expression:` ist unzulässig. Wird ein Zwischenwert gebraucht, legt man ihn vor der Bedingung an. Eine Fallunterscheidung mit `match` kann gleichzeitig den vorhandenen Wert binden.

```phos
def next_number(value Int?) -> Int?:
    number := value?
    return number + 1

def main():
    found := next_number(Some(8))
    missing := next_number(None)
    label := match found:
        None: "leer"
        Some(number): f"Wert {number}"
    fallback := missing || 0
    print(label, fallback)
```

Anstelle von `Some(number)` kann bei einem einfachen Optional auch direkt `number` stehen. Der Arm für `None` bleibt erforderlich, sofern kein allgemeiner Auffangarm den Fall abdeckt.

## Ersatzwerte und Besitz

`value || fallback` wertet den rechten Ausdruck nur bei `None` aus. Für einen kopierbaren primitiven Inhalt erhält die neue Bindung einen eigenen Wert. Bei vorhandenen nicht primitiven Inhalten kann die Auswahl lesend ausleihen. Die Quelle bleibt dabei verwendbar. Das gilt auch, wenn der andere Zweig einen frischen Ersatzwert erzeugen würde.

Liefern beide Zweige eigene Werte, übernimmt die Bindung den ausgewählten Wert. Für eine unabhängige Kopie einer ausgeliehenen Auswahl zuerst den Ausdruck mit `||` binden und erst danach `owned := display!copy` schreiben. Siehe [Besitz und Ausleihen](02-ownership.md).

## Weiterreichen und verschachtelte Rückgaben

Das `?` hinter einem optionalen Ausdruck liefert dessen Inhalt oder gibt sofort `None` aus der Funktion zurück. Der äußere Rückgabetyp muss optional sein. So kann etwa `user?.profile?.nickname?` in einer passenden Funktion mehrere optionale Zugriffe hintereinander ausführen.

`Result[Str?, Str]` unterscheidet drei Fälle.

| Rückgabe | Bedeutung |
|---|---|
| `return "Ada"` | Erfolg mit Wert |
| `return None` | Erfolg ohne Wert |
| `return Err("ungültig")` | Fehler |

Bei einem solchen Ergebnis verarbeitet das erste `?` den [Fehler](03-errors.md). Übrig bleibt `Str?`. Ein weiteres `?` für den fehlenden Text ist in einer Funktion mit äußerem `Result` unzulässig. Hier braucht es einen eigenen Umgang mit `None`. Bei mehrfach verschachtelten optionalen Typen macht `Some(None)` die vorhandene äußere und die fehlende innere Ebene ausdrücklich sichtbar.
