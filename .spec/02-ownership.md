# 02 — Besitz, Ausleihen und Freigabe

Eine Bindung kann einen Wert besitzen oder ihn ausleihen. Für einen nicht primitiven Wert bezeichnet `other := user` eine lesende Ausleihe. Solange `other` noch verwendet wird, darf der Besitzer den Wert weder ändern noch abgeben. Bei primitiven Zahlen, `Bool` und `Char` erhält die neue Bindung eine Kopie. Auch eine kleine selbst definierte Struktur wird nicht allein wegen ihrer Größe automatisch kopiert.

## Übergaben

| Parameter | Aufruf mit benanntem Objekt | Wirkung |
|---|---|---|
| `user User` oder `user User!read` | `show(user)` | Funktion darf lesen, der Besitzer behält den Wert |
| `user User!mut` | `update(user!mut)` | Funktion darf den Wert exklusiv ändern |
| `user User!take` | `store(user!take)` | Funktion übernimmt den Wert |
| `user User!take` | `store(user!copy)` | Funktion erhält eine unabhängige Kopie, falls der Typ kopierbar ist |

```phos
type User all:
    score Int

def update(user User!mut):
    user.score += 10

def store(user User!take):
    print(user.score)

def main():
    user := User(score=70)
    backup := user!copy
    update(user!mut)
    store(user!take)
    print(backup.score)
    backup!drop
```

Die Ausgabe lautet `80` und dann `70`. Nach `store(user!take)` ist der Name `user` verbraucht. `backup!drop` gibt die Kopie sofort frei. Eine Ausleihe lässt sich weder verschieben noch freigeben, als wäre sie ein eigener Wert.

Ein frisch erzeugter Wert kann unmittelbar in einen besitzenden Parameter, ein Feld oder eine Liste gehen. Bei `store(User(score=80))` existiert kein bisheriger Besitzer, der seinen Zugriff verlieren könnte. Beim Einfügen einer benannten Struktur in eine Liste ist der Besitzwechsel dagegen sichtbar, etwa `users.append(user!take)`.

Eine [feste Bindung](01-bindings.md) schließt Änderungen über `!mut` aus. Lesen, Kopieren, Abgeben und Freigeben sind möglich, soweit der Typ und bestehende Ausleihen es erlauben.

## Methoden und Rückgaben

Der Empfänger `self` ist standardmäßig lesend ausgeliehen. `self!mut` erlaubt Änderungen, `self!take` verbraucht den Empfänger. Beim Methodenaufruf steht der Modus bereits in der Methodendeklaration.

```phos
type Profile all:
    name Str

def Profile.label(self) -> Str!read:
    return self.name

def Profile.reset(self!mut):
    self.name = "Gast"

def main():
    profile := Profile(name="Ada")
    saved := profile.label()!copy
    profile.reset()
    print(saved, profile.label())
```

Eine Rückgabe ohne Zusatz übergibt einen eigenen Wert. Freie Funktionen geben eigene Werte zurück. Methoden dürfen über `-> Str!read` aus dem Empfänger ausleihen. Für `-> Str!mut` braucht der Empfänger `self!mut`. Das gilt auch für Methodensignaturen in Contracts.

Die Quelle einer geliehenen Rückgabe muss im Empfänger liegen. Das können Felder, Elemente oder Rückgaben weiterer Methoden sein. Lokale eigene Werte, andere Parameter und ein verbrauchter Empfänger scheiden aus. Felder besitzen ihre Inhalte. Die Syntax sieht keine frei benannten Lebensdauern für geliehene Felder vor.

## Muster und Kopierbarkeit

`match value:` leiht einen vorhandenen nicht primitiven Wert lesend aus. `match value!take:` überträgt den Besitz an die Musterbindungen. Bei `match value!mut:` wirken Änderungen an diesen Bindungen auf den ursprünglichen Wert.

Der Compiler prüft die Kopierbarkeit rekursiv über Felder, Varianten, optionale Werte, `Result` und Container. Ein Typ mit `__before_free__` ist nicht kopierbar. Das gilt auch für eine Liste solcher Ressourcen. Generischer Code kann die Kopierbarkeit mit `[Item Clone]` verlangen. Soll eine Ressource dupliziert werden, braucht der Typ dafür eine eigene Operation, die gegebenenfalls fehlschlagen kann.

## Freigabereihenfolge

```phos
type Handle all:
    number Int

def Handle.__before_free__(self!mut):
    print("frei", self.number)

def main():
    first := Handle(number=1)
    second := Handle(number=2)
    print(first.number, second.number)
```

`__before_free__` hat genau einen Parameter `self!mut` und keinen Rückgabewert. Im Beispiel wird zuerst `second` und danach `first` freigegeben. Bei vorzeitigem `return` oder beim Weiterreichen eines Fehlers mit `?` gilt dieselbe umgekehrte Reihenfolge für die noch besessenen lokalen Werte.

Eine vollständig erzeugte Struktur führt zuerst ihre eigene Freigabemethode aus. Dann werden ihre Felder in Deklarationsreihenfolge freigegeben. Scheitert die Konstruktion, entfällt die äußere Methode. Schon erzeugte Werte werden dennoch freigegeben.

Eine explizite Methode wie `close(self!take) -> Result[None, Str]` kann Fehler melden. Sie muss den geschlossenen Zustand vermerken, damit `__before_free__` dieselbe externe Ressource kein zweites Mal schließt.
