# Testprozesse parallel ausführen

Entwurf für [`execute_prepared_tests`](../../phos/src/lib/testing/runner.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Fertige Testprogramme in begrenzten Gruppen starten. Die Artefakt-Lease bis zum Prozessende halten. Pro Test eigene Ausgabedateien und Frist ab dem Start verwenden. Ergebnisse und Laufzeiten erst im aufrufenden Thread in Testreihenfolge ausgeben.

## Regressionstests

Zwei wartende Testprozesse müssen sich nachweislich überlappen. Einen Timeout zwischen zwei erfolgreichen Tests auslösen und prüfen, dass nur sein Kindprozess beendet wird. Gemeinsame Ressourcen und einen seriellen Ausweg vor dem Standardbetrieb klären.

## Messung

Kalte und warme Läufe getrennt messen. Zum Start sind keine gleichzeitigen Builds nötig.
