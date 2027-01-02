# Versuch für breite Ganzzahlen mit LLVM IR

**Status: zurückgestellt.** Der [Rust-Backendpfad](../13-backends-tooling.md)
bleibt der Standard. Das Experiment soll klären, ob einzelne Rechenoperationen
für feste Breiten von 256 bis 4096 Bit schneller werden und was der zusätzliche
Buildschritt kostet. BigInt hat eine dynamische Breite und bleibt unabhängig davon.

## Was bisher funktioniert

Die [Laufzeit aus PR #14](../../phos/src/lib/backend/rust/runtime.rs)
speichert für I256 vier Wörter und ein separates Vorzeichen. LLVM IR kann einen
Wert direkt als `i256` ausdrücken. Ob eine Operation vorzeichenbehaftet ist,
bestimmt der Befehl. Beispiel einer geprüften Addition im Zweierkomplement:

```llvm
declare {i256, i1} @llvm.sadd.with.overflow.i256(i256, i256)

define i8 @phos_add(ptr %out, ptr %a, ptr %b) {
  %x = load i256, ptr %a, align 8
  %y = load i256, ptr %b, align 8
  %r = call {i256, i1} @llvm.sadd.with.overflow.i256(i256 %x, i256 %y)
  %sum = extractvalue {i256, i1} %r, 0
  %overflow = extractvalue {i256, i1} %r, 1
  store i256 %sum, ptr %out, align 8
  %flag = zext i1 %overflow to i8
  ret i8 %flag
}
```

Zum Nachstellen den Block als `add.ll` speichern und mit
`clang -O3 -S -x ir add.ll -o -` ansehen. Mit `clang -O3 -c add.ll -o add.o`
und `rustc -O -C link-arg=add.o probe.rs` lässt sich ein Rust-Testtreiber anbinden.
Die C-Schnittstelle erhält drei gültige, jeweils 32 Byte große und auf acht
Byte ausgerichtete Speicherbereiche. Der Treiber muss die Wortreihenfolge des
Ziels beachten und bei gesetztem Rückgabeflag das Ergebnis verwerfen.
Ein Cast der bisherigen Rust-Struktur wäre falsch.

Auf Apple Silicon mit Clang 21 ergab der Rechenkern einmal `adds`, dreimal
`adcs` und einmal `cset` für das Überlaufflag. Vier lokale Proben bestanden
(−1 + 1, Übertrag über drei Wörter, Maximum + 1 und Minimum − 1).
Laden, Speichern, Aufruf und Umwandlungen kommen hinzu. Ein Zeitvorteil ist offen.

## Versuchsplan für die spätere Umsetzung

1. Einen isolierten Testtreiber unter `.dev/` bauen. Dieselben Eingabedaten
   durch die Rust-Referenz und optionale LLVM-Objekte schicken. Mit I256 und
   U256 beginnen, dann 512, 1024, 2048 und 4096 Bit separat bewerten.
2. Addition, Subtraktion, Multiplikation, Division, Rest und beide Shifts
   vergleichen. Die [Sprachregeln](../06-data-types.md) in Dev und Prod
   bewahren. Vor Division und Rest Null sowie Minimum mit −1 abfangen,
   vor Shifts negative und zu große Abstände prüfen. LLVM darf für ungültige
   Eingaben keinen undefinierten Wert an das Programm weiterreichen.
3. Bestehende Testvektoren in `phos/tests/wide-fixed-*.tsv` und reproduzierbare
   Zufallsfälle vergleichen. Grenzwerte, Überträge, Fehlermeldungen und
   Vorzeichenerweiterung einbeziehen. Fehlende Backend-Unterstützung je
   Operation und Ziel dokumentieren und den Rust-Pfad erhalten.
4. ARM64 und x86-64 mit gleichen Ziel- und Optimierungseinstellungen messen.
   Dynamische Eingaben und eine geprüfte Prüfsumme verhindern Wegoptimieren.
   Warm laufen lassen, abwechselnd mindestens 15 Durchläufe je Variante
   messen und Median und Streuung angeben. Rechenkern und vollständigen
   Phos-Aufruf inklusive Konvertierung und Funktionsgrenze getrennt ausweisen.
5. Zusätzlich Binärgröße, Buildzeit mit kaltem und warmem Cache und mögliche
   Kosten durch ausbleibendes Inlining erfassen. Bei Integration Ziel,
   IR-Inhalt, LLVM-Version und Flags in den Cache-Schlüssel aufnehmen.

Erst bei korrekten Ergebnissen und reproduzierbarem Gewinn im vollständigen
Programm pro Operation über eine Integration entscheiden. Die normale CLI
soll ohne zusätzlich installiertes LLVM funktionieren.
