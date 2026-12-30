# Aufnahme in die Phos-Stdlib

Über alle Libs zusammen dürfen höchstens drei neue Module gleichzeitig
in der Queue stehen. Ein begonnenes Modul belegt seinen Platz bis zum
Merge oder zur ausdrücklichen Rücknahme. Die Tabelle ist der aktuelle Stand.

| Platz | Modul | Aufnahme-PR |
| --- | --- | --- |
| 1 | — | — |
| 2 | — | — |
| 3 | — | — |

Pro Modul einen eigenen PR anlegen, bei Bedarf zunächst als Entwurf.
Den vollständigen Modulpfad und den Link zu diesem PR zusammen auf dem
Standardbranch eintragen. Im Aufnahme-PR auf diese Queue verweisen und
den eigenen Platz beim Merge wieder freigeben. Bei einem geschlossenen
PR ohne Merge den Eintrag separat entfernen. Bei drei belegten Plätzen
wartet das nächste Modul außerhalb der Queue.

Die [Vorschläge im Index](.spec/stdlib/README.md) und die Entwicklung
externer Pakete in `phos_libs` belegen keine Plätze.
