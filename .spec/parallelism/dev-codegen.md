# Rust-Code für Dev-Module parallel erzeugen

Entwurf für [`build_dev`](../../phos/src/lib/backend/rust/dev.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Nach der API-Analyse je Modul Rust-Quelltext, C-Anteile und Quellzuordnung als eigenes Ergebnis erzeugen. Die Ergebnisse in begrenzten Gruppen abholen. Cache-Zugriffe und Linkreihenfolge zunächst beim Aufrufer belassen.

## Regressionstests

Bei zwei Geschwistern und einem gemeinsamen Import generierten Text und Fehlerzeilen mit dem seriellen Pfad vergleichen. C-Abhängigkeiten dürfen weder fehlen noch doppelt erscheinen.

## Messung

Zeit der Codegenerierung und Spitzenspeicher getrennt von rustc messen.
