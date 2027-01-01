# Paket-Store für externe Git-Quellen

Unter `$PHOS_HOME/external-modules-v0.1/<Quelle>/@v<Version>/<Commit>/`
liegen die Quellen in `package/`. Die ursprüngliche Quelle bleibt auch
bei einer Transportumleitung Teil der Identität. Der volle Commit aus
`phos.lock` hat Vorrang vor dem Tag.

## Umfang

Git fordert den Commit mit `--depth=1 --filter=blob:none` an. Phos liest
`phos.toml` im Stamm dieses Commits. Eine Bibliothek und ihre Programme
teilen sich den Quellbaum. Dateien und Ordner mit führendem Punkt bleiben auf jeder Ebene
bei neuen Git-Quellen außerhalb des Stores. Lokal findet `phos test`
auch Phos-Dateien unter `.tests/`. Die Auswahl
mit `--bin` ändert weder den Store-Pfad noch die Versionsauswahl.
Server ohne Filterunterstützung können den gesamten Commit übertragen.

Weitere Git-Abhängigkeiten folgen aus dem Manifest. Für explizite Hashes
und aufgelöstes `@current` lautet der Ordner `@commit/<Commit>`.
Ältere Quellen mit `#Paket` verwenden weiterhin `phos.mod.toml` und
paketspezifische Tags. Fixierte Kopien in `cache/packages` bleiben lesbar.

## Lebensdauer

- `meta.toml` enthält die Anforderung, Erstellungszeit und letzte Nutzung
  in Unix-Sekunden sowie die Summe der Dateigrößen in Bytes.
- Eine kurze Sperre pro Version koordiniert Veröffentlichung, Zugriff und
  Entfernung. Während der Nutzung bleibt eine gemeinsame Sperre auf `lease`.
- Die automatische Bereinigung prüft Einträge beim regulären GC-Lauf.
  Ab 30 Tagen ohne Nutzung darf sie einen Eintrag exklusiv sperren und
  entfernen. Eine Datei `keep` im Commit-Ordner schützt ihn dauerhaft.
  Beschädigte Metadaten verhindern die automatische Löschung.
- `PHOS_CACHE_TTL=0` deaktiviert den automatischen Lauf. Manuelles
  `phos cache clean` einschließlich `--all` lässt externe Quellen bestehen.
  Für dauerhaft verfügbare Projektkopien dient `phos mod vendor`.
