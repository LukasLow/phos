# Python und Rust als optionale Abhängigkeiten

Eine Anwendung wählt ihre Fremdbibliotheken ausdrücklich aus. Reine
Phos-Programme sollen ohne Python auskommen. Die C-ABI legt fest, wie
Funktionen über Sprachgrenzen hinweg aufgerufen werden. Sie löst keine
Pakete aus Cargo oder PyPI auf.

## Eine Rust-Bibliothek aus Phos aufrufen

[Kapitel 12](12-interop.md) beschreibt die vorhandenen Wege. Rust-Code kann
direkt in einer `def!rs`-Funktion oder in einer lokalen Rust-Datei stehen.
Für eine separat gebaute Bibliothek kann `def!c` bereits einen C-Header
und ein statisches Archiv per `extern` einbinden. Den Bau der Bibliothek
übernimmt im ersten Versuch der Anbieter. Phos startet dafür kein Cargo.

Als erster gemeinsamer Test dient eine Rust-Funktion, die den Gesamtpreis
in Cent berechnet. Ihr Adapter exportiert über die C-ABI zwei Eingaben
und ein Ergebnis vom Typ `int64_t`. Rust-Referenzen, generische Typen,
Strings und Container bleiben im Adapter. Eine Rust-Panik darf die
ABI-Grenze nicht überschreiten.

Preis und Menge müssen nichtnegativ sein. Die Rust-Funktion prüft die
Multiplikation auf Überlauf. Bei ungültigen Werten oder Überlauf liefert
sie einen negativen Fehlercode. Die Phos-Funktion übersetzt das Ergebnis
in ein `Result`. Dieses Fehlerprotokoll funktioniert hier, weil ein gültiger
Gesamtpreis nie negativ ist.

Zur Abnahme soll Phos die erlaubten ABI-Typen prüfen und vor dem ersten
nativen Build-Schritt oder dem Laden der Bibliothek die Freigabe prüfen.
Die heutigen [API-Berechtigungen](15-api.md) beschreiben Zugriffe.
Ein Eintrag wie `ffi:c` allein erzwingt diese Prüfung noch nicht.

| Prüffall | Erwartung |
| --- | --- |
| Drei Artikel zu je 450 Cent | Erfolg mit 1350 Cent |
| Negativer Preis oder negative Menge | Behandelter Fehler |
| Größter positiver I64-Wert mal zwei | Behandelter Überlauf |
| Fehlende Freigabe | Abbruch vor dem nativen Build oder Laden |

## Phos aus Python aufrufen

Für bestehende Python-Projekte soll Python das Hauptprogramm bleiben.
Dafür muss Phos eine Bibliothek bauen und Funktionen mit einer definierten
C-ABI exportieren können. Python könnte sie dann etwa mit `ctypes` laden.
Dieser Bibliotheksbuild und die Exportregeln sind noch zu entwickeln.

## Python aus Phos aufrufen

Als ersten Schritt soll eine Phos-Anwendung einen separaten Python-Prozess
starten können. Jede Nachricht enthält eine begrenzte Anfrage. Vor der
Umsetzung sind die erlaubten Aufrufe, die Python-Umgebung, Größen- und
Zeitlimits, Fehlerantworten sowie Abbruch und Prozessende festzulegen.
Nur Anwendungen, die diesen Weg wählen, benötigen eine passende
Python-Installation. Ein eigener Prozess ist allein keine Sandbox.

Bei vielen kurzen Aufrufen soll eine Messung zeigen, ob sich eingebettetes
CPython lohnt. Dafür müssen die Auslieferung des Interpreters, die
Lebensdauer von Python-Objekten, Threads und die Übersetzung von Ausnahmen
in Phos-Fehler geklärt sein.
