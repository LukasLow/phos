# Mehrere Phos-Dateien parallel formatieren

Entwurf für [`run`](../../phos/src/cli/args/fmt.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Die CLI akzeptiert bisher genau einen Dateipfad. Zuerst eine explizite Mehrdatei-Auswahl festlegen. Pro Datei unabhängig formatieren, doppelte Ziele vor dem Schreiben erkennen und Meldungen geordnet ausgeben. Das Verhalten für eine Datei bewahren.

## Regressionstests

Gemischte unveränderte und veränderte Dateien, doppelte Pfade und einen Lesefehler abdecken. Im Prüfmodus darf sich keine Datei ändern. Ein zweiter Formatierlauf muss identisch bleiben.

## Messung

Viele kleine Dateien und große Einzeldateien vergleichen. Keine implizite rekursive Änderung eines Verzeichnisses.
