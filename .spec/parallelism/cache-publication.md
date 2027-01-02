# Gleichzeitige Builds im Cache koordinieren

Entwurf für [`Session::start`](../../phos/src/lib/cache/gc/collect.rs) auf Basis des [Schedulers](../../phos/src/lib/greenthreads/scheduler.rs).

## Umsetzung

Die lange exklusive Sitzung in Reservierung, private Erzeugung und kurze Veröffentlichung trennen. Gleiche Schlüssel zusammenführen. Aktive Eingaben und Ausgaben während der Garbage Collection schützen. Eine feste Sperrreihenfolge und Aufräumen nach Abbruch definieren.

## Regressionstests

Zwei CLI-Prozesse mit identischem und mit verschiedenem Schlüssel starten. Währenddessen Bereinigung anfordern und einen Erzeuger abbrechen. Ein Folgebuild darf kein halbfertiges Artefakt als Treffer erkennen.

## Messung

Wartezeit auf die Sperre und doppelte Compilerstarts zählen. Pfade mit #25 abstimmen.
