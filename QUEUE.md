# Aufnahme in die Phos-Stdlib

[Offene Kandidaten auf GitHub](https://github.com/LukasLow/phos/pulls?q=is%3Apr+is%3Aopen+label%3A%22stdlib%3Aadmission%22+sort%3Acreated-desc)
· [Aktive Plätze ermitteln](currentque.py)

Im Repo-Stamm zeigt `python3 currentque.py` die aktiven Aufnahme-PRs.
Für Skripte gibt es `python3 currentque.py --json`. Die Abfrage liest
die öffentliche GitHub-API ohne Anmeldung. Ein Fehler beendet sie mit
einem Fehlercode. Er bedeutet nicht, dass die Queue leer ist.

1. Pro Modul einen PR mit dem vollständigen Modulpfad im Titel anlegen,
   zum Beispiel `stdlib: prim:bit – Bitoperationen für U64`. Im PR auf
   diese Seite verweisen. Die Datei selbst braucht keinen neuen Eintrag.
2. LukasLow vergibt das Label `stdlib:admission`. Das Skript prüft am
   letzten Label-Ereignis, welcher Account es vergeben hat. Die GitHub-Suche
   zeigt auch Kandidaten ohne diese Prüfung.
3. Die drei **zuletzt erstellten** offenen PRs mit gültigem Label sind aktiv,
   einschließlich Drafts. Maßgeblich ist das Erstellungsdatum des PRs.
   Bei mehr als drei Kandidaten wartet der jeweils ältere. Ein neuerer
   Kandidat kann damit einen bereits aktiven verdrängen.
4. Bei Merge, Schließen oder Entfernen des Labels rückt der nächste
   Kandidat beim erneuten Aufruf automatisch nach.

Die Queue ist eine Übersicht. GitHub blockiert durch diese Regel keinen
Merge. Die [Vorschläge im Index](.spec/stdlib/README.md) und die Entwicklung
in `phos_libs` belegen keine Plätze.
