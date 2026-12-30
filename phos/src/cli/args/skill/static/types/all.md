# all · Daten mit gemeinsamen Feldern

Ein Rechteck hat immer eine Breite und eine Höhe. In `main.phos` steht
jedes Feld in einer eigenen Zeile. Die Methode folgt außerhalb des Typs.

```phos
type Rechteck all:
    breite Int
    hoehe Int

def Rechteck.flaeche(self) -> Int:
    return self.breite * self.hoehe

def main():
    bild := Rechteck(breite=6, hoehe=7)
    print(bild.flaeche())
```

Hier gibt `phos run ./main.phos` die Fläche `42` aus.
Die benannten Argumente ordnen die Werte den Feldern zu. Mit `self`
liest die Methode das Rechteck, auf dem du sie aufrufst.

Ein Signal ohne Daten schreibst du als `type Shutdown all` ohne Doppelpunkt.
