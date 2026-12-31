# Entwurf: Gemeinsame Repository-Snapshots für Pakete

Status: offene Entscheidung; keine Implementierung.

## Ausgangslage

Paket, Version und Commit bestimmen derzeit einen Cache-Eintrag, obwohl ein Git-Stand den vollständigen Quellbaum enthält. Mehrere Pakete aus demselben Repository und Commit können daher denselben Quellbaum mehrfach speichern.

## Ziel

- Einen physischen, unveränderlichen Snapshot pro kanonischer Repository-Identität und exaktem Commit gemeinsam nutzen.
- Paketname, Version, Alias und Lockfile-Pin weiterhin getrennt behandeln. Paketpfade werden aus der Manifestzuordnung aufgelöst; mehrere Pakete müssen ihre unabhängigen Identitäten behalten.
- Unterschiedliche Commits bleiben getrennt. Nur benötigte Module werden kompiliert. Lokale Pfadabhängigkeiten bleiben unverändert.
- Bestehende Caches und die explizite Cache-Bereinigung berücksichtigen; eine gemeinsam genutzte Quelle darf nicht entfernt werden, solange ein Paket sie benötigt.

## Abnahme vor Implementierung

- Zwei Pakete aus einem Commit teilen einen Quellbaum; Pakete aus unterschiedlichen Commits nicht.
- Wiederholte Offline-Auflösung mit gültigen Pins funktioniert; fehlende Quellen werden weiterhin eindeutig gemeldet.
- Bestehende Paket-/Versionsauflösung, Typidentität, Vendor-Verhalten und Cache-Bereinigung bleiben verständlich und getestet.

Keine Zusage einer bestimmten Leistungsverbesserung vor Messung.
