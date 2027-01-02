# 14 — Verteilte Programme und Actors

**Entwurf.** Dieses Kapitel hält offene Sprachfragen fest. Der aktuelle
Phos-Compiler stellt keine Actor- oder Cluster-Laufzeit bereit. Für lokale
Aufgaben gelten die Regeln aus [Kapitel 07](07-concurrency.md).

## Ziel

Ein Dienst soll lokal beginnen und später auf mehreren Rechnern laufen
können. Ein Actor besitzt seinen veränderlichen Zustand. Zwei Aufrufe dürfen
ihn nicht gleichzeitig verändern. Der Aufrufer übergibt eine Nachricht
und erhält gegebenenfalls eine Antwort. Adressen anderer Prozesse sind
keine gültigen Referenzen auf lokale Daten.

Ein Beispiel ist ein Warenkorb pro Kundenkennung. Zwei Anfragen für
denselben Warenkorb brauchen eine definierte Reihenfolge. Unabhängige
Warenkörbe können parallel arbeiten. Geht die Antwort beim Speichern
verloren, weiß der Aufrufer zunächst nicht, ob die Änderung wirksam wurde.
Eine Wiederholung darf keine zweite Bestellung verursachen.

## Noch zu entscheiden

- **Identität und Lebensdauer.** Wer legt die Instanz an, wo liegt ihr
  Zustand und wann endet sie bei Inaktivität? Ein absichtliches Beenden
  muss vom Neustart nach einem Ausfall unterscheidbar bleiben.
- **Besitz.** Welche Werte dürfen eine Aufgabengrenze überschreiten?
  Wann ist eine Kopie nötig, wann genügt die Übergabe des Besitzes?
  Wie behandelt Phos lokale Ressourcen wie geöffnete Dateien?
- **Antworten.** Wie unterscheiden sich Senden, Warten und Anfragen mit
  Zeitlimit? Wie werden fehlende Empfänger und abgebrochene Verbindungen
  als Fehler sichtbar? Was passiert bei gegenseitigem Warten?
- **Verteilung.** Eine einzelne zuständige Instanz, eine Gruppe mit
  Arbeitsverteilung und eine Veröffentlichung an alle Empfänger haben
  verschiedene Zustellregeln. Für langsame Empfänger sind Grenzen der
  Warteschlange und der Umgang mit veralteten Nachrichten festzulegen.
- **Ausfall.** Wer darf bei einer Netztrennung weiterhin schreiben?
  Welche Daten überleben einen Neustart? Wie vermeidet der Betreiber
  parallele Besitzer derselben Identität?
- **Versionen.** Ein schrittweiser Rollout kann verschiedene Versionen
  gleichzeitig betreiben. Ein [API-Vertrag](15-api.md) allein legt weder
  das Nachrichtenformat noch die Migration gespeicherter Zustände fest.
- **Ausführung.** Native Prozesse, abgeschirmte Laufzeiten und das
  Ersetzen einzelner Codeeinheiten haben unterschiedliche Anforderungen
  an Isolation und Ressourcen. Eine Wahl steht noch aus.

Die frühere Skizze zu Actor-Schlüsselwörtern und Zusätzen für
Veröffentlichung, Abonnement und Leerlauf bleibt ein Entwurf. Die
konkrete Actor-Syntax hängt von diesen Entscheidungen ab. Lokale,
synchrone Ereignisse mit freien Funktionen sind in [Kapitel 07](07-concurrency.md) beschrieben.
