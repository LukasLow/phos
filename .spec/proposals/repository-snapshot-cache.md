# Paket-Store für externe Git-Quellen

Unter `$PHOS_HOME/external-modules-v0.1/<Quelle>/<Paket>@v<Version>/<Commit>/`
liegen die Quellen in `package/`. Die ursprüngliche Quelle bleibt auch
bei einer Transportumleitung Teil der Identität. Der volle Commit aus
`phos.lock` hat Vorrang vor dem Tag.

## Umfang

Git fordert den Commit mit `--depth=1 --filter=blob:none` an. Phos liest
`phos.repo.toml` aus diesem Commit, lädt die Inhalte des gewählten
Ordners gebündelt und legt eine lokale Zuordnung für den Einstieg an.
Einzeldateien verwenden ihren Ordner. Ist die Repository-Wurzel selbst
der Paketordner, umfasst das Paket den gesamten Baum. Server ohne
Filterunterstützung können beim Fetch den gesamten Commit übertragen.

Erst die lokale `phos.toml` bestimmt die weiteren Downloads.
`current` nutzt dieselbe Quelle und den Commit des Elternpakets.
Die Ordner heißen `<Paket>@current/<Commit>` für Workspace-Mitglieder
und `<Paket>@commit/<Commit>` für explizite Hashes.
Der Store unter `cache/packages` bleibt als schreibgeschützte Ausweichquelle
für exakte Pins erhalten. Fehlt `phos.repo.toml`, kann Phos ältere Git-,
Cache- und Vendor-Stände mit `phos.workspace.toml` oder `phos.mod.toml`
lesen. Bei `phos.mod.toml` werden registrierte Geschwisterpfade wie
`../net_ip` aus demselben Commit separat nachgeladen.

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
