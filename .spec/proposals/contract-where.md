# Statische Bedingungen für Contracts

Entwurf für die Zeit nach [dem `has:`-Block](https://github.com/LukasLow/phos/pull/76).
Der Compiler unterstützt die folgende Schreibweise noch nicht.

## Ziel

Mit `has:` lässt sich festlegen, welche Methoden ein Typ anbieten muss.
Ein zusätzlicher `where:`-Block könnte die zulässigen Typen weiter einschränken.
Als erstes Beispiel eignet sich die Wortbreite einer Ganzzahl.

```text
type SmallUnsigned contract:
    where:
        unsigned(self)
        bit:width(self) <= 32
```

Die Namen für die Typabfragen sind Platzhalter. In diesem Beispiel bezeichnet
`self` den konkreten Typ, den der Aufrufer für den Typparameter einsetzt.
Der Compiler müsste alle Bedingungen nachweisen, bevor er den Aufruf zulässt.

## Vorschlag für die Prüfung

- Ein Contract darf `has:`, `where:` oder beide Blöcke je einmal enthalten.
  Jeder vorhandene Block enthält mindestens einen Eintrag. Alle Einträge gelten gemeinsam.
- Für `SmallUnsigned` sollen `U8` und `U32` zulässig sein. Bei `I32` scheitert
  die Vorzeichenprüfung, bei `U64` die Breitenprüfung.
- Die Diagnose nennt am Aufruf den konkreten Typ und verweist auf die
  fehlgeschlagene Bedingung im Contract.
- Eine Bedingung muss zur Übersetzungszeit entscheidbar sein. Der Compiler
  darf dafür keinen Projektcode ausführen und keine Laufzeitprüfung einfügen.

## Offene Entscheidungen

Wie stellt Phos Typinformationen bereit? Wie unterscheidet die Syntax einen
Typ von einem Wert? Welche Ausdrücke sind für die statische Prüfung erlaubt?
Wie werden Anforderungen durch weitere generische Funktionen weitergereicht?

Wertbedingungen wie `type Percent Int where self in 0..=100` bleiben unberührt.
Vorbedingungen an Funktionsparametern und Beweise über das Verhalten einer
Methode wie `empty()` gehören zu eigenen Entwurfsfragen.
