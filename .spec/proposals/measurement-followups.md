# Entwurf: Weitere reproduzierbare Compiler-Messungen

Status: offene Messaufgaben, keine Implementierung.

Die separat vorgeschlagenen lokalen Messprogramme sollen Quellskalierung, Importkosten und kontrollierte Änderungen dokumentieren. Weitere Messungen müssen auch `.tests/` und explizite Modul-Reexports berücksichtigen, ohne von einer schon integrierten betroffenen Testauswahl auszugehen. Eine weitere Messreihe kann vollständig ausgeführte und ausgewählte Tests in gleichartigen synthetischen Projekten vergleichen. Ergebnisse müssen anhand der erwarteten Testausgaben und Statuswerte geprüft werden, bevor Laufzeiten ausgewertet werden.

Spezielle Experimente am nativen Backend sind davon getrennt und benötigen eine klar begrenzte, tatsächlich verfügbare lokale Testumgebung. Alte Messwerte sind keine Leistungsreferenz für den aktuellen Compiler.

Abnahme: dokumentierte Fixtures, eindeutige Compiler-Version, isolierte Cache-Zustände, nachvollziehbare Messmethodik, gültige und ungültige Ergebnisse getrennt. Keine CI-Änderung und keine gemessenen Werte in diesem Vorschlag.
