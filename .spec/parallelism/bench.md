# Benchmark-Historie parallel einlesen

Entwurf für [`History::list`](../../phos/src/cli/args/bench/history.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Zuerst zulässige Einträge erfassen. Unabhängige Berichte in begrenzten Gruppen lesen und prüfen. Sortierung und Fehlerauswahl zentral vornehmen. Referenzlauf, Aufwärmen und einzelne Messungen bleiben zur Vermeidung gegenseitiger CPU-Konkurrenz seriell.

## Regressionstests

Leere, kleine und große Historien sowie ungültige Berichte vergleichen. Reihenfolge und Fehler müssen reproduzierbar bleiben. Das Format phos-bench-v1 und die Zahl der Stichproben bleiben unverändert.

## Messung

Historien mit 1, 100 und 1000 Einträgen messen. Parallelisierung nur bei belegtem Vorteil aktivieren.
