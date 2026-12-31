# Lint-Pläne für mehrere Dateien parallel erstellen

Entwurf für [`Plan::create`](../../phos/src/lib/lint/lint.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Eine explizite Mehrdatei-Auswahl mit fmt abstimmen. Korrekturpläne pro Datei parallel erzeugen und Diagnosen in Eingabereihenfolge ausgeben. Vor einer Korrektur Dateiidentität und ursprünglichen Inhalt erneut prüfen. Schreibzugriffe geordnet lassen.

## Regressionstests

Datei zwischen Planung und Anwendung verändern. Die Korrektur muss abgelehnt werden. Linkschutz, doppelte Ziele, reine Diagnose und stabile Reihenfolge prüfen.

## Messung

Planung und Schreiben separat messen. Einzeldateien behalten den direkten Pfad.
