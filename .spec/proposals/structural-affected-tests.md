# Entwurf: Weitere strukturelle Änderungen bei betroffenen Tests

Status: offene Erweiterung, keine Implementierung.

Die Auswahl betroffener Tests soll lokale Änderungen an Quellen und Abhängigkeiten nachvollziehbar berücksichtigen. Weitere Kombinationen aus Hinzufügen, Entfernen, Umbenennen und geänderten Importen sind getrennt zu spezifizieren.

Bei Unsicherheit bleibt der vollständige ausgewählte Testumfang der richtige Fallback. Ein bloßer Dateiname darf keine ausreichende Begründung dafür sein, einen Test wegzulassen.

Abnahme: gewöhnliche synthetische Projekte mit nachvollziehbaren erwarteten Testmengen, identischen Namensfiltern sowie Dev-/Prod-Verhalten prüfen. Ausgabe und Fallback verständlich dokumentieren. Keine Änderung der CI oder Testausführung in diesem Entwurf.
