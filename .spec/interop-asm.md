# Entwurf für `def!asm`

Dieser Vorschlag ist noch keine Sprachfunktion. Für Anwendungs- und
Bibliothekscode bleibt eine gewöhnliche Phos-Funktion der Ausgangspunkt.
Erst wenn Messungen und der erzeugte Maschinencode eine konkrete Lücke
zeigen, kommt eine kleine, architekturspezifische Variante infrage.

## Eine Signatur für alle Ziele

Das Beispiel zählt führende Nullbits einschließlich aller 64 Bits bei null.
Es illustriert nur den Entwurf. Die Auswahl der Implementierung benutzt
das vorhandene [comptime if](13-backends-tooling.md).

```text
import build

comptime if build:ARCH == "arm64":
    def!asm leading_zeros(value U64) -> Int:
        return asm(value) -> Int {
            "clz {out}, {value}"
        }
else:
    def leading_zeros(value U64) -> Int:
        remaining := value
        zeros := 64
        while remaining != 0:
            remaining = remaining >> 1
            zeros -= 1
        return zeros
```

Der Aufruf bleibt auf jedem Ziel gleich. Die Zielarchitektur bestimmt
die Instruktionen, `build:OS` bei Bedarf die Betriebssystemvariante.
Optionale CPU-Erweiterungen sind durch die Architektur allein nicht
garantiert. Für sie müsste eine spätere Erweiterung die Fähigkeit der
laufenden CPU prüfen und andernfalls die portable Variante auswählen.
Eine dynamische Funktionsauswahl wie ELF IFUNC gehört nicht zum ersten Schritt.

## Grenzen des ersten Prototyps

- Wie bei [Rust und C](12-interop.md) kennzeichnet das Ausrufezeichen
  die Fremdsprache. Die öffentliche API muss nativen Code ausweisen.
  Die genaue Schreibweise der Berechtigung bleibt offen.
- Zunächst genau ein ganzzahliger 64-Bit-Eingang und ein solches Ergebnis.
  Das Backend weist den benannten Operanden Register zu. Es prüft Namen,
  Typen, Ziel und Verfügbarkeit vor dem Übersetzen des aktiven Zweigs.
  Inaktive Varianten dürfen keinen fremden Assembler voraussetzen.
- Im ersten Versuch nur geprüfte Registeroperationen ohne implizite
  Registeränderungen, Speicherzugriffe, Sprünge oder Aufrufe zulassen.
  Eine Liste unterstützter Instruktionen samt Operandenschema begrenzt
  den Versuch. Freier Assemblertext wäre eine eigene Vertrauensgrenze.
- Im Rust-Backend lässt sich die Abbildung auf
  [Inline-Assembler](https://doc.rust-lang.org/reference/inline-assembly.html)
  erproben. Bei einem nicht unterstützten aktiven Ziel muss die Diagnose
  auf die Phos-Quellstelle zeigen. Das Backend darf den Block nie ignorieren.

## Vor einer Aufnahme

1. Portable und native Variante mit denselben Grenzwerten und generierten
   Eingaben in beiden Profilen prüfen, auch auf einem zweiten Ziel ohne
   die Instruktion. Signatur und Fehlerverhalten müssen übereinstimmen.
2. Falsche Operanden, unerlaubte Instruktionen und fehlende Zielunterstützung
   durch negative Tests absichern. Ziel und aktivierte CPU-Merkmale in den
   Cache-Schlüssel aufnehmen.
3. Optimierten Maschinencode und Laufzeit mit reinem Phos vergleichen.
   Lässt sich die Lücke durch eine allgemeine Compileroptimierung schließen,
   hat diese Vorrang. Für `prim:bit` setzt der Entwurf nichts voraus.
