# Testdateien parallel durchsuchen

Entwurf für [`has_tests`](../../phos/src/cli/args/test.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Die sortierte Dateiliste in begrenzten Gruppen einlesen und pro Datei prüfen, ob sie Tests enthält. Für Auflistung und Ausführung dieselbe Auswahl verwenden. Alle Filter und die Prüfung vor dem ersten Prozessstart erhalten.

## Regressionstests

Bei mehreren ungültigen Dateien muss derselbe erste Fehler erscheinen. Liste, Filter und leere Auswahl mit einem Worker vergleichen. Bei fehlerhafter Vorbereitung darf kein Test laufen.

## Messung

Viele Dateien ohne Tests sowie wenige große Testdateien messen. Nur ausgewählte Graphen behalten.
