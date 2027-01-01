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

## Weitere Entwicklungsziele

Die folgenden Punkte sind offene Arbeitspakete, keine bereits verfügbaren Funktionen. Die Reihenfolge der bestehenden Roadmap bleibt bestehen: Erst eine verlässliche Frontend-Analyse, dann darauf aufbauende Werkzeuge und weitere Backends. Jedes Arbeitspaket braucht nachvollziehbare Akzeptanztests. Bibliotheken werden außerhalb des Compiler-Repositories entwickelt; diese Roadmap beschreibt die Compiler- und Werkzeugseite.

### Inkrementelles Frontend und lokale Werkzeuge

- [ ] Eine versionierte Eingabeübersicht für unveränderte Projekte untersuchen: Quelldateien, Manifest, Abhängigkeiten, Provider, Profile, Compiler-/Toolchain-Version sowie tatsächlich gelesene Template- und Asset-Eingaben. Ein schneller Vorabpfad darf nur bei nachweislich unveränderten relevanten Eingaben wiederverwenden. Bei unklarem Zustand läuft die normale Analyse.
- [ ] Aufwand und Korrektheit von Bibliotheksauflösung und Validierung messen. Nicht importierte Bibliotheken sollen keinen unnötigen Analyseaufwand verursachen. Die bestehenden getrennten Kopf- und Rumpf-Fingerprints durch präzisere Abhängigkeitsbeziehungen ergänzen, nicht durch eine zweite parallele Cache-Architektur ersetzen.
- [ ] Stabile, Gültigkeitsbereich und Projekt berücksichtigende Symbol-Identitäten sowie explizite Abhängigkeitskanten entwickeln. Namensgleichheit allein genügt nicht. Seit den expliziten Modulbindungen unterscheiden wir lokale `import`-Bindungen von öffentlichen `include`-Bindungen; ein gemeinsam gespeicherter Git-Stand ersetzt keine logische Paketidentität. Tests sollen private Änderungen, öffentliche Signaturänderungen, Aliase sowie noch nicht gespeicherte Editor-Inhalte abdecken.
- [ ] Ein versioniertes Diagnoseformat für lokale Werkzeuge definieren: Ursprung, Quelldatei, Spanne, Schweregrad und Unterscheidung zwischen Frontend- und Backend-Diagnosen. Ein Tool-Aufruf soll dieselbe relevante Diagnose liefern wie eine vollständige Analyse.
- [ ] Inkrementelle und parallele Backend-Arbeit kontrolliert vergleichen; gleiche Ergebnisse und Diagnosen, reproduzierbare Toolchain sowie CPU-, Speicher- und Zeitaufwand sind Teil der Entscheidung. Keine Beschleunigung versprechen, bevor sie gemessen wurde.
- [ ] Betroffene Tests und zuvor fehlgeschlagene Tests gezielt auswählen können. Bei unvollständiger Abhängigkeitsinformation muss die vollständige Testausführung möglich bleiben; eine Teilmenge ersetzt keine vorgeschriebenen Prüfungen.

**Offene Designentscheidung:** Ob ein optionaler lokaler Frontend-Dienst einen messbaren Vorteil bietet. Vor einer Umsetzung sind Projektidentität, Isolation offener Projekte, Lebensdauer, Abbruch, Speicher-/Ressourcengrenzen und das Verhalten ohne Dienst zu klären. Der normale CLI-Pfad muss ohne laufenden Dienst funktionieren.

### Zielartefakte und Interoperabilität

Die Auswahl eines nativen Zielsystems ist nicht mit der Erzeugung eines lauffähigen Artefakts für ein fremdes Ziel gleichzusetzen. Die bestehenden Beschreibungen zu [Backends und Werkzeugen](13-backends-tooling.md), [Interop](12-interop.md) und [API](15-api.md) bilden die Grundlage.

- [ ] Reproduzierbare WASI- und Browser-Artefakte getrennt erfassen und jeweils in einem passenden Host tatsächlich ausführen. Fehler bei nicht unterstützten Ziel-/Toolchain-Kombinationen sollen eindeutig sein.
- [ ] Ein explizites, versioniertes Import-/Export- und Speicherlayout für WebAssembly festlegen. Numerische Layouts, Ausrichtung, Byte-Reihenfolge und Bereichsgrenzen müssen durch Host-Tests belegt werden. Geborgte Speicheransichten sind auf den vereinbarten Aufruf begrenzt. Allokation, Freigabe und ungültige oder bereits freigegebene Bereiche brauchen klare Verträge. Host-Funktionen werden ausdrücklich deklariert, nicht implizit vorausgesetzt.
- [ ] Native statische und dynamische Bibliotheksartefakte mit definiertem öffentlichem ABI untersuchen. Rust-interne Artefakte und Rust-Quelltext-Export sind davon zu unterscheiden. Erst nach Wahl des ABI: deterministische C-Header für öffentliche Exporte, Typ-/Layout- und Lebensdauerverträge sowie echte Verbraucher-Tests.
- [ ] Erst nach verifizierter Browser-/WASI-Ausführung eine nachvollziehbare Offline-Anleitung anbieten. Danach Größe und Laufzeitkosten messen: Transfer, Übersetzung, Instanziierung, Initialisierung und erster Aufruf getrennt betrachten; Korrektheit bleibt Voraussetzung.

**Offene Designentscheidungen:** ABI-Versionierung und Eigentumsmodell für Host-Speicher; Paket- und Abhängigkeitsregeln für FFI-Freigaben; Fehlergrenzen für Host-Aufrufe. Deklarative Berechtigungen sind keine Laufzeit-Sandbox. Insbesondere nativer Fremdcode darf nicht als durch den Compiler isoliert beschrieben werden.

### Test- und Diagnosewerkzeuge

- [ ] Stabile Test-Deskriptoren um explizite Testgruppen ergänzen. Gruppenzugehörigkeit, Kombination mit Filtern und das Verhalten einer leeren Auswahl sollen eindeutig und reproduzierbar sein.
- [ ] Begrenzte lokale Tests mit generierten synthetischen Eingaben untersuchen. Anzahl, Laufzeit und Eingabeumfang begrenzen; Seed und tatsächlich getesteten Fall erfassen. Wiederholung desselben Falls darf nicht vom Zeitpunkt oder der Prozessreihenfolge abhängen.
- [ ] Lokale Wiederholung eines gespeicherten Testfehlers ermöglichen, einschließlich Testidentität, Seed/Eingabe, Compiler und Profil. Eine optionale begrenzte Verkleinerung des Gegenbeispiels muss die relevante Fehlerart erhalten und den wirklich ausgeführten Fall berichten.
- [ ] Auf dem stabilen Symbol- und Abhängigkeitsgraphen Aufrufer-/Aufrufziele sowie möglicherweise unerreichbare interne Deklarationen bestimmen. Öffentliche Exporte, Profile, dynamische und unaufgelöste Kanten berücksichtigen. Unerreichbarkeit ist eine Diagnose, kein automatisches Löschen.
- [ ] Die bestehenden Zeit-, Speicher- und Größenmessungen durch kontrollierte Zuordnung von Allokationen und Kopien zu Phasen oder Funktionen ergänzen. Anzahl, Bytes und Spitzenwert unterscheiden. Einen geborgten und einen ausdrücklich kopierten Datenpuffer bei gleicher Semantik und Ressourcenfreigabe vergleichen; Messaufwand und nicht zuordenbare Fremdaufrufe transparent machen.

### Rust-Export und externe Pakete

- [ ] Einen begrenzten lokalen Rust-Quelltext-Export mit unabhängigem Cargo-Verbraucher prüfen, bevor Export über Projekt- oder Paketgrenzen erweitert wird. Abhängigkeiten, native Quellen und zusätzliche Dateien benötigen eigene, ausdrückliche Verträge.
- [ ] Separat versionierte externe Bibliotheksquellen und explizite Abhängigkeits-/Feature-Auswahl untersuchen. Keine vollständige Bibliothekssammlung in das Compiler-Repository übernehmen. Versions- und Freigabeverträge sowie reproduzierbare Verbraucher-Tests zuerst klären.

**Offene Designentscheidungen:** Wie Rust-Aufrufer künftig mit wiederherstellbaren Fehlern und fatalen Laufzeitprüfungen umgehen; die CLI-Fehlersemantik darf sich dabei nicht stillschweigend ändern. Ob und in welcher begrenzten Form gemischte lokale Quellprojekte oder explizit gesperrte Cargo-Abhängigkeiten integriert werden, bleibt ebenso offen. Diese Roadmap verspricht kein automatisches Auflösen, Herunterladen oder Aktivieren externer Abhängigkeiten.
