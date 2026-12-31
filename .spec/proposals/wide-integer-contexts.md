# Entwurf: Weitere Kontexte großer Ganzzahlen

Status: offene Sprachentscheidung, keine Implementierung.

Für feste große Ganzzahltypen werden weitere eindeutige Deklarations-, Zuweisungs-, Rückgabe- und Modulkontexte benötigt. Typidentität, Besitzregeln und dokumentierte arithmetische Fehler bleiben dabei erhalten.

Die Semantik variabler Breiten ist eine getrennte Entscheidung. Ein beliebig großer Laufzeittyp, neue Bibliotheken, ABI- und Layout-Versprechen sind nicht Teil dieses Entwurfs.

Abnahme: unterstützte Kontexte und Grenzen ausdrücklich definieren, kleine gewöhnliche Rechenbeispiele und Fehlersituationen in Dev und Prod prüfen. Nicht unterstützte Kontexte bleiben klar diagnostiziert.
