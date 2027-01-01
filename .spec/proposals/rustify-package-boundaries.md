# Entwurf: Paketgrenzen im Rust-Export

Status: offene Architekturentscheidung, keine Implementierung.

Der separat vorgeschlagene Quelltextexport soll lokale Phos-Bibliotheken und deren Abhängigkeiten zusammen mit genau einer Laufzeit in ein Rust-Projekt aufnehmen. Diese Notiz setzt dessen Prüfung voraus und behauptet nicht, dass der Compiler den Export bereits anbietet. Eine weitere Entscheidung ist, ob der Export alternativ getrennte Cargo-Pakete für Bibliotheken ausgeben soll.

Zu klären: gemeinsame Typidentität bei mehrfach verwendeten Bibliotheken, eindeutige Paketzuordnung, reproduzierbare relative Pfade und Erhalt der tatsächlich verwendeten Quellen und Lizenzen. Die öffentliche API folgt dabei den expliziten `include`-Bindungen, während `import` lokal bleibt. Ein gemeinsam gespeicherter Git-Stand ersetzt nicht die logische Paket- und Modulidentität. Eine zusätzliche Cargo-Paketstruktur darf nicht als neue Netz- oder Beschaffungsfunktion verstanden werden.

Abnahme: gewöhnliche lokale Bibliotheksbeispiele mit einer gemeinsam genutzten Abhängigkeit offline in Dev und Release prüfen. Dokumentieren, welche Paketstruktur tatsächlich erzeugt wird. Keine neue Quelle, native Fremdfunktion oder Toolchain-Installation in diesem Entwurf.
