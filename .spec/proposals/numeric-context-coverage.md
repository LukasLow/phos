# Entwurf: Weitere numerische Kontexte

Status: offene Sprachentscheidung, keine Implementierung.

Der Compiler muss die Bedeutung von numerischen Literalen und Operationen in eindeutig typisierten Ausdrücken konsistent behandeln. Die bereits geprüften konkreten skalaren und Sammlungskontexte bleiben unverändert.

Offen ist die weitere Abdeckung von gebundenen Rückgabewerten, optionalen Werten, verschachtelten Ausdrücken und eindeutig deklarierten Aufrufkontexten. Unklare oder nicht unterstützte Fälle dürfen nicht stillschweigend einen anderen Typ erhalten.

Abnahme: vor einer Erweiterung die genaue Semantik anhand kleiner gewöhnlicher Sprachbeispiele klären; gültige und ungültige Fälle getrennt in Dev und Prod prüfen. Keine pauschale Behauptung vollständiger Typinferenz.
