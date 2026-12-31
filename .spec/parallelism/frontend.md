# Lexer und Parser je Quelldatei parallel einsetzen

Entwurf für [`visit_module`](../../phos/src/lib/compiler/04-imports/load.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Nur bestätigte erreichbare Dateien einplanen. Pro Datei Quelltext, Tokens, Syntaxbaum und Diagnosen zusammenhalten. Zustandsbehaftete Template-Registrierung geordnet ausführen. Abfragen der Registry pro Modul zuordnen und nach dem Einfrieren erneut auswerten.

## Regressionstests

Mit mehreren Template-Lesern und einer bedingten Definition Syntaxbäume, erste Diagnose und Fingerprints gegen serielle Ausführung prüfen. Eine ungültige unerreichbare Datei muss unberührt bleiben.

## Messung

Zeit für Lesen, Lexen und Parsen sowie maximal gleichzeitig gehaltene Quelldaten erfassen.
