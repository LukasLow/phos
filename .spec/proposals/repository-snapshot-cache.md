# Paket-Store für externe Git-Quellen

Unter `$PHOS_HOME/external-modules-v0.1/<Quelle>/<Paket>@v<Version>/<Commit>/`
liegen die Quellen in `package/`. Die ursprüngliche Quelle bleibt auch
bei einer Transportumleitung Teil der Identität. Der volle Commit aus
`phos.lock` hat Vorrang vor dem Tag.

## Umfang

Ein flacher Eintrag enthält den ausgewählten Ordner und eine auf diesen
Ordner angepasste Zuordnung in `phos.mod.toml`. Für relative Abhängigkeiten,
geerbte Manifeste und Einzeldateien bleiben die nötigen Repository-Pfade
erhalten. Einzeldateien verwenden ihren Ordner einschließlich Geschwistern.
Ist die Repository-Wurzel selbst der Paketordner, umfasst das Paket den
gesamten Baum. Ein flacher Git-Fetch kann vorübergehend alle Objekte des
Commits laden. Die temporären Git-Daten werden nach dem Abruf entfernt.

Git-Abhängigkeiten werden separat aufgelöst. Relative Pfadabhängigkeiten
werden innerhalb desselben Commits rekursiv verfolgt. Der bisherige
Store unter `cache/packages` bleibt als schreibgeschützte Ausweichquelle
für exakte Pins erhalten.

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
