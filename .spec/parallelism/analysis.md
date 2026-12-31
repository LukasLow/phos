# Typen und Ownership unabhängiger Module parallel prüfen

Entwurf für [`build_all_apis`](../../phos/src/lib/compiler/06-types/analysis.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Fertige APIs, Typinformationen und private Symbolschlüssel als unveränderliche Eingabe bereitstellen. Unabhängige Module mit eigenem veränderlichem Syntaxbaum prüfen. Änderungen an gemeinsamen Tabellen erst geordnet übernehmen.

## Regressionstests

Zwei Imports mit gleichem Kurznamen und privatem Reexport sowie einen Ownership-Fehler in beiden Zweigen prüfen. Sichtbarkeit, Aliasauflösung und Fehlerreihenfolge müssen gleich bleiben.

## Messung

Breite Graphen messen und die Kosten zusätzlicher Kopien der Symboltabellen ausweisen.
