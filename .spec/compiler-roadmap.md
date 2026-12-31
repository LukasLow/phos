# Compiler-Roadmap für Phos

Der erste Meilenstein ist ein eigenständiges `phos check` für reinen
Phos-Code. Heute erzeugt [der Checker](../phos/src/lib/compiler/check.rs)
auch bei dieser Prüfung Rust-Code und ruft bei Bedarf `rustc` auf.
[Kapitel 13](13-backends-tooling.md) beschreibt den aktuellen Stand.
Die folgenden Meilensteine sind Entwicklungsziele.

## 1. Sprachregeln vollständig in Phos prüfen

`phos check` soll ein Projekt aus reinen Phos-Quellen einschließlich seiner
Importe ohne installierte Rust-, LLVM- oder C-Werkzeuge prüfen können.
Ein leerer Cache muss genügen. Dieselben Prüfungen sollen einem Language
Server zur Verfügung stehen.

Ausgangspunkt ist die [gemeinsame Modulanalyse](../phos/src/lib/compiler/06-types/analysis.rs)
für Check und Build. Für jede Diagnose, die heute erst aus dem erzeugten
Rust-Code kommt, halten wir ein kleines Phos-Beispiel fest. Dann übernehmen
wir die betreffende Sprachregel in den Checker.

- Namen, Importzyklen, Typinferenz, Generics und vollständige Fallabdeckung prüfen.
- Fehlerpfade, optionale Werte, Kurzschlussauswertung und Zahlenüberläufe abdecken.
- Besitzwechsel, Ausleihen, Lebenszeiten und Freigaben über Zweige, Schleifen
  und frühe Rückgaben verfolgen.
- Nachweise für Indexgrenzen und `where` nach Änderungen erneut beurteilen.
- Zugriffe nebenläufiger Aufgaben prüfen und die Wirkung von Aufrufen
  auf Datei- und Netzwerkzugriffe ermitteln. Die heutigen
  [Berechtigungsangaben](15-api.md) sind deklarativ.

Beim Bauen prüft Rust den erzeugten Code weiter. Eine Abweichung zwischen
beiden Prüfungen bekommt einen Regressionstest. Bei [nativer Interop](12-interop.md)
muss der Checker kenntlich machen, welche Fremdsprachenanteile eine
zusätzliche Prüfung durch die jeweilige Toolchain erfordern.

## 2. Interne Darstellungen und Phasengrenzen festlegen

Jede Phase beschreibt ihre Eingaben, ihr Ergebnis, die danach gültigen
Garantien und die Herkunft der Quellpositionen. Die folgende Aufteilung ist
ein Vorschlag. Die Reihenfolge darf sich ändern. Der Compiler kann einzelne
Schritte etwa nach einer Template-Expansion erneut durchlaufen.

| Schritte | Aufgabe |
| --- | --- |
| `01-source`, `02-lexer`, `03-parser` | Quellen, Tokens und Syntaxbaum mit Quellpositionen |
| `04-imports`, `05-symbols`, `06-types`, `07-comptime` | Aktive Module, aufgelöste Namen, Typen und Auswertung zur Übersetzungszeit |
| `08-ownership`, `09-lifetimes`, `10-bounds`, `11-effects` | Besitz, Lebenszeiten, Bereichsnachweise und Effekte |
| `12-control-flow`, `13-lowering` | Kontrollfluss, Fehlerpfade und Freigaben für alle Backends explizit darstellen |
| `14-optimization`, `15-codegen` | Geprüfte Operationen optimieren und Zielcode erzeugen |

Die gemeinsame, geprüfte Zwischendarstellung (IR) soll so viel Information
enthalten, dass jedes Backend dieselben Regeln für Besitz, Fehler und
Überläufe umsetzen kann. Die Phasennamen legen keine Dateistruktur fest.

## 3. Den Compiler schrittweise in Phos schreiben

Wir beginnen mit der CLI und ihrer Argumentverarbeitung. Danach folgen
Projektverwaltung, Manifest und Cache, anschließend Lexer und Parser,
Analysen, Codegenerierung und die verbleibenden Laufzeitkomponenten.
Mit `def!rs` und `extern` können bestehende Rust-Dateien über schmale
Phos-Schnittstellen weiterarbeiten.

Für jeden Schritt vergleichen wir die alte und die neue Implementierung
mit denselben Eingaben. Das Ziel ist erreicht, wenn der in Phos geschriebene
Compiler sich selbst bauen kann und der so erzeugte Compiler die gemeinsame
Testsuite besteht.

## 4. Rust und LLVM parallel prüfen

Aus derselben geprüften IR soll neben dem Rust-Backend ein eigenes
LLVM-Backend Programme erzeugen. Beide Wege bleiben während der Erprobung
auch für `prod` verfügbar. Der Vergleich beginnt mit der Korrektheit.

- Gleiche Eingaben, Diagnosen, Rückgabewerte, Ausgaben und Fehlerpfade prüfen.
  An Ressourcen die Anzahl und Reihenfolge der Freigaben beobachten.
- Kalte Builds, unveränderte Folge-Builds und Änderungen an Funktionskörpern
  oder öffentlichen Signaturen getrennt messen. Zeiten für Phos und die
  nachgelagerte Toolchain getrennt ausweisen.
- Laufzeit, Speicherbedarf und Binärgröße bei gleicher Arbeitslast vergleichen.
  Quellstand, Hardware, Toolchain, Profil und Streuung festhalten.

Für den Laufzeitvergleich zunächst Timer, Aufgabenwechsel und Abbruch
isoliert prüfen. Bei teilweise abgeschlossener Ein- und Ausgabe klären,
welche Daten erhalten bleiben. HTTP-Vergleiche mit Go und Rust gehören
in das jeweilige Paket unter `.dev/`. Vor Lastmessungen müssen Status
und Inhalt der Antworten übereinstimmen.

## 5. Direkte Maschinencode-Erzeugung

Erst wenn der LLVM-Weg die Sprachregeln und die relevanten Programme
zuverlässig abdeckt, entscheiden wir über die Ablösung des Rust-Backends.
Danach können wir direkte Codeerzeugung etwa für ARM64 und x86-64 gegen
LLVM prüfen. Für jeden Zielprozessor gelten dieselben Vergleichskriterien.

## Langfristige Ziele für Speicher und Optimierung

Die folgenden Ziele gelten für alle Backends. Die [Besitzregeln](02-ownership.md)
bestimmen, wer einen Wert verwenden darf und wann eine Ressource freigegeben
wird. Die Wahl des Speicherorts darf daran nichts ändern.

- **Kompakte Listen und Maps.** Für die Nutzdaten einer `List[U8]` soll
  ein Byte pro Element genügen. Bei Listen und Maps wollen wir die Zahl
  der Allokationen beim Anlegen und Vergrößern senken. Auch nach einem
  Pufferwechsel müssen alle gültigen [Ansichten](06-data-types.md) auf
  die richtigen Daten zeigen.
- **Stack oder Heap.** Die Escape-Analyse soll erkennen, welche Werte
  lokal bleiben. Kleine lokale Werte können auf dem Stack liegen. Bei
  Rückgaben, gespeicherten Referenzen und [nebenläufigen Aufgaben](07-concurrency.md)
  muss der Speicher bis zur letzten erlaubten Nutzung gültig bleiben.
  Bei unklarer Lebensdauer entfällt die Stackoptimierung.
- **Lokale Arenen ohne Garbage Collector.** Temporäre Werte mit gemeinsamer
  Lebensdauer sollen ihren Speicher am Blockende oder nach einem
  Schleifendurchlauf gemeinsam freigeben können. Das gilt auch bei
  `break`, `continue`, `return` und `?`. Werte, die länger benötigt
  werden, müssen von Anfang an einen ausreichend langlebigen Speicherort
  erhalten.
- **Deterministische Freigabe.** Jede übernommene Ressource wird genau
  einmal freigegeben, auch in verschachtelten Feldern, Listen und Maps.
  Scheitert die Konstruktion, räumt der bisherige Besitzer die bereits
  erzeugten Teile auf. Nach einem Besitzwechsel ist der neue Besitzer
  zuständig. Die Freigabe einer Arena darf keinen Aufruf von
  `__before_free__` überspringen oder verdoppeln.
- **Geprüfte Schleifen und SIMD.** Bereichs- und Überlaufprüfungen dürfen
  nur entfallen, wenn der Compiler ihre Einhaltung nachweist. Bei einer
  Byte-Summe kann er etwa aus Startwert, Länge und maximalem Bytewert
  ableiten, ob jede Teilsumme in den Zieltyp passt. Dann kann das Backend
  mehrere Elemente gleichzeitig verarbeiten. Andernfalls bleibt der
  geprüfte Rechenweg erhalten.

Für jede Optimierung vergleichen wir eine optimierte und eine unveränderte
Variante. Tests prüfen Ergebnisse, Fehler und die Reihenfolge der Freigaben
auch bei leeren Eingaben, Grenzwerten und vorzeitigen Abbrüchen. Wir messen
Laufzeit, Allokationen und Spitzenspeicher. Bei langen Schleifen prüfen wir
zusätzlich, ob der Speicherbedarf bei gleichbleibender Menge langlebiger
Daten mit der Zahl der Durchläufe wächst.

## Abnahme über alle Meilensteine

- Jede beschlossene Regel erhält einen gültigen und einen ungültigen Fall.
  Laufzeitverhalten wird mit kompilierten Programmen und erwarteten
  Ergebnissen geprüft.
- `phos check` und `phos build` melden denselben Sprachfehler an derselben
  Phos-Quellposition, auch nach Template-Expansion. Eine nicht unterstützte
  Operation muss eine Diagnose liefern.
- Bei gleichem aktivem Quelltext gelten dieselben Sprachregeln in `dev`
  und `prod`, für Anwendungen, Bibliotheken und Templates. Bewusst
  profilabhängige Zweige prüfen wir mit ihren jeweiligen Erwartungen.
- Entscheidend ist der gemeinsame Testlauf nach der Integration. Dazu
  gehören die betroffenen Pakete und die unterstützten Zielplattformen.

## Ideen für schnellere Testläufe

Diese Punkte sind Vorschläge für Messungen. Die [Testsyntax](15-api.md#tests)
bleibt vorerst unverändert.

- Tests aus aktiven API-Verträgen und auf Modulebene in einem Testplan
  sammeln. Vor einer Beschränkung auf Modulebene die Migration vorhandener
  Tests und die Zuordnung zur API klären. Dasselbe für Benchmarks prüfen.
- Bei `build` und `run` keine Testprogramme erzeugen. Für `test` einen
  Schlüssel je Fall aus Testkörper, Abhängigkeiten, Profil und Toolchain
  prüfen. Quellpositionen in Fehlermeldungen müssen aktuell bleiben.
- Gemeinsam genutzte Module einmal bauen. Einzelne Testprogramme mit einem
  gemeinsamen Binary pro Modul vergleichen, das je Fall in einem eigenen
  Prozess startet. Linkzeit, Isolation und Fehler einzelner Fälle messen.
- Unabhängige Tests mit begrenzter Parallelität ausführen. Ausgabe,
  Timeouts und Reihenfolge prüfen. Kalte und warme Läufe sowie die Änderung
  einer einzigen Assertion in Dev und Prod vergleichen.
