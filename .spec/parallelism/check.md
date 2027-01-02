# Unabhängige Metadatenprüfungen parallel ausführen

Entwurf für [`check_with_context`](../../phos/src/lib/compiler/check.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Effektive Head-Hashes in Abhängigkeitsreihenfolge bestimmen. Fehlende Metadaten unabhängiger Module begrenzt parallel erzeugen. Erst nach Erfolg die zugehörigen Prüfmarker veröffentlichen. Treffer und Fehler zentral zählen.

## Regressionstests

Eine reine Body-Änderung und eine weitergereichte Signaturänderung getrennt prüfen. Ein fehlgeschlagener Zweig darf keinen gültigen Marker hinterlassen. Ein warmer Folgelauf muss dieselben Treffer liefern.

## Messung

Anzahl der rustc-Aufrufe und Dauer bei kaltem Cache, warmem Cache und Einzeländerung vergleichen.
