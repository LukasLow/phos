# Entwurf: Paketgrenzen im Rust-Export

Status: offene Architekturentscheidung, keine Implementierung.

Der Quelltextexport kann lokale Phos-Bibliotheken und deren Abhängigkeiten zusammen mit genau einer Laufzeit in ein Rust-Projekt aufnehmen. Eine weitere Entscheidung ist, ob der Export alternativ getrennte Cargo-Pakete für Bibliotheken ausgeben soll.

Zu klären: gemeinsame Typidentität bei mehrfach verwendeten Bibliotheken, eindeutige Paketzuordnung, reproduzierbare relative Pfade und Erhalt der tatsächlich verwendeten Quellen und Lizenzen. Eine zusätzliche Cargo-Paketstruktur darf nicht als neue Netz- oder Beschaffungsfunktion verstanden werden.

Abnahme: gewöhnliche lokale Bibliotheksbeispiele mit einer gemeinsam genutzten Abhängigkeit offline in Dev und Release prüfen. Dokumentieren, welche Paketstruktur tatsächlich erzeugt wird. Keine neue Quelle, native Fremdfunktion oder Toolchain-Installation in diesem Entwurf.
