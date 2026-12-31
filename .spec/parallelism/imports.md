# Importpfade parallel auflösen

Entwurf für [`visit_module`](../../phos/src/lib/compiler/04-imports/load.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Nach Auswertung der aktiven Importe die Pfade unabhängiger Geschwister parallel bestimmen. Den Graphen und die Liste besuchter Module zentral in Quellreihenfolge aktualisieren. Nur Kanten im aktuellen Rekursionspfad sind Zykluskandidaten.

## Regressionstests

Gemeinsamen Import im Diamantgraphen genau einmal besuchen. Echten Zyklus, unbenutzte fehlerhafte Datei, fehlenden Ordner-Einstieg und gleichzeitiges Vorkommen von x.phos und x/__init__.phos prüfen.

## Messung

Breite und tiefe Importbäume vergleichen. Bei einer einzelnen Kante keinen Thread starten.
