# Unabhängige Dev-Bibliotheken parallel kompilieren

Entwurf für [`build_dev`](../../phos/src/lib/backend/rust/dev.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Für jedes Modul offene lokale Abhängigkeiten zählen. Nur startbereite Bibliotheken mit vollständigen externen Artefaktpfaden an rustc geben. Gleichzeitige Prozesse begrenzen und das Hauptprogramm zuletzt linken. Die Cache-Session bleibt beim Koordinator.

## Regressionstests

Diamantgraph mit einem gemeinsamen Blatt prüfen. Das Blatt einmal bauen, beide Zweige überlappen lassen und bei einem Fehler den Link verhindern. Alle gestarteten Prozesse abwarten.

## Messung

Kette und breiten Graphen bei leerem und warmem Cache mit einem und mehreren Prozessen messen. Die Cache-Sperre muss dafür innerhalb einer Session nicht entfallen.
