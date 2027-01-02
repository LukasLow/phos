# 15 — Öffentliche Verträge, Dokumentation und Tests

`api module:` dokumentiert ein Modul. `api def` und `api templ` beschreiben
eine Zusage zu einer lokalen Funktion, Methode oder einem Template.
Die Zusage ist optional. Die [Modulregeln](09-modules-stdlib.md)
bestimmen, wie ein Name erreichbar ist. Eine Funktion ohne Vertrag kann man
weiterhin aufrufen und testen.

## Modulüberblick

Pro Moduldatei ist auf oberster Ebene höchstens ein `api module:` zulässig.
Der Block enthält genau ein `docs:` mit den unten beschriebenen Feldern.
Er hat weder einen eigenen Namen noch eine Signatur, Version oder Tests.
Er deklariert keine Exporte und verändert keinen Funktionsvertrag.
Ein Wechsel zwischen `math.phos` und `math/__init__.phos` erhält den
Modulpfad und den Überblick. Die Texte benachbarter Dateien werden
auch bei Reexporten nicht zusammengeführt.

`phos api docs .main` zeigt den Überblick vor den öffentlichen Deklarationen.
`phos api docs .main:double` und `--errors` lassen den Überblick weg.
`phos api search --kind module` durchsucht `summary` und `description`.
Die Trefferliste zeigt die erste Zeile. Ein reiner Dokumentationswechsel
bleibt für `phos api diff` ohne Wirkung.

## Ein vollständiger Vertrag

```phos
api module:
    docs:
        summary "Ganze Zahlen verdoppeln und das Ergebnis ausgeben."
        description "double liefert den Wert. show schreibt ihn auf die Konsole."
        example:
            show(21)
        see:
            .main:double
            .main:show

api def double:
    version "0.0.1"
    docs:
        summary "Verdoppelt eine ganze Zahl."
        description """
            Gibt die Summe aus value und value zurück.
            Für eine direkte Ausgabe gibt es show.
        """
        example:
            print(double(3))
        see:
            .main:show
    input:
        value Int
    output Int
    errors None
    permission None

    test "positive Zahl":
        assert double(3) == 6

def double(value Int) -> Int:
    return value * 2

def show(value Int):
    print(double(value))
```

Der [ausführbare Beispielcode](../examples/api/main.phos) enthält auch einen
Test für negative Zahlen und prüft die Ausgabe von `show`.

## Vertrag und Implementierung

- `api def name:` bindet eine Funktion, `api def User.adult:` eine Methode.
  Unter `input` steht bei einer Methode zuerst `self`, gegebenenfalls mit
  Zugriffsmodus. Generische Parameter gehören an den Namen.
- `api templ name:` beschreibt ein lokales [Template](08-macros.md).
  Der Compiler prüft, dass das Template existiert. Seine freie
  Eingabesyntax lässt sich damit nicht vollständig beschreiben.
- Für jede aktive Funktionszusage muss genau eine passende lokale Definition
  existieren. Name, generische Parameter, Reihenfolge, Parameternamen,
  Typen, Zugriffsmodi und Ergebnis müssen übereinstimmen.
- Pflichtfelder sind `version`, `input`, `output` und `errors`. Die Version
  ist ein nicht leerer Text. Sie beschreibt, ab wann diese Form gilt.
  Die Paketauflösung verwendet das Manifest und die Lockdatei.
- `input None` steht für eine leere Parameterliste. Sonst erhält jeder
  Parameter eine eigene eingerückte Zeile. Lesender Standardzugriff und
  explizites `!read` sind beim Eingang gleichwertig.
- `output` bezeichnet den Erfolgswert. Bei `errors None` ist er der
  Rückgabetyp. `output Int` zusammen mit `errors Str` verlangt
  `-> Int || Str` oder gleichwertig `-> Result[Int, Str]`. Eine Funktion ohne Rückgabewert verwendet `output None`.

## Der Block `docs`

Jeder Vertrag darf einen eingerückten Dokumentationsblock enthalten.
Er darf folgende Felder in beliebiger Reihenfolge enthalten.

| Feld | Inhalt |
| --- | --- |
| `summary` | Ein nicht leerer, einzeiliger Text für die Suche. |
| `description` | Ein nicht leerer Text in Anführungszeichen. Drei doppelte Anführungszeichen erlauben mehrere Zeilen. |
| `example:` | Ein eingerückter Block mit Phos-Anweisungen. Mehrere Beispiele stehen in Quellreihenfolge. |
| `see:` | Ein eingerückter Verweis pro Zeile, jeweils in Importpfadsyntax, optional mit Methodenname. |

Nur `example` ist wiederholbar. Zu den zulässigen Verweisen gehören
`.main:show`, `"client":users:User.adult` und `web:http:get`. Die Syntax
wird geprüft. Das Ziel muss zum Lesen der Dokumentation nicht installiert
sein. Doppelte Verweise innerhalb einer Liste sind Fehler.

Der Parser prüft die Syntax eines Beispiels. Der Compiler übernimmt es
weder in den Funktionskörper noch in den Testlauf. Es gibt keine Typprüfung
oder Template-Ausführung für Beispiele. Verwende für überprüfbare Aussagen
einen `test`-Block. Ein direkt unter `api` stehendes `description` aus älteren
Quellen bleibt gültig. Eine zweite Beschreibung unter `docs` wäre mehrdeutig
und wird abgelehnt.

## Tests

`test "Name":` ist direkt im Vertrag und auf Modulebene zulässig. Tests
brauchen keinen Programmeinstieg. `assert` verlangt einen Wahrheitswert.
`stdout()` liest die im Test erfasste Ausgabe. Bei regulären Builds laufen
keine Tests. Entfernte Verträge steuern keine aktiven Tests mehr bei.

`phos test --since REF` kann den gewählten Testumfang anhand des gemeinsamen
Git-Vorfahren, der lokalen Änderungen und der tatsächlich geladenen
Quellgraphen einschränken. Der erste begrenzte Modus prüft nur kleine,
reguläre lokale Projekte mit bereits versionierten Phos-Dateien. Die
Testsuche verwendet auch `.tests/`; öffentliche Reexporte mit `include`
fallen in dieser begrenzten Auswahl zunächst auf den vollen Umfang zurück,
auch wenn nur ein früherer geprüfter Git-Blob einer geänderten Datei das
`include` enthält (Basis, HEAD oder Index).
Eine einzelne neu versionierte gewöhnliche Testdatei auf Projektebene kann
ebenfalls allein gewählt werden, wenn alle bisherigen Dateien unverändert
sind, sämtliche Phos-Dateien auf dieser Ebene ohne Imports auskommen und
der tatsächliche Testgraph jedes gewählten Tests nur seine eigene Datei
enthält. Eine einzelne isolierte entfernte versionierte gewöhnliche
Testdatei führt im vollständigen Projektumfang zu null betroffenen
verbleibenden Tests; auch der unveränderliche entfernte Blob muss
importfrei sein, alle verbleibenden Dateien unverändert und ihre
Testgraphen isoliert. Eine einzelne isolierte Umbenennung mit identischem
Blob wählt ausschließlich die neuen Test-IDs, unter denselben
Voraussetzungen und nur im vollständigen Projektumfang. Eine einzelne
versionierte Umbenennung einer identischen importfreien Quelle zusammen
mit genau einer versionierten Importänderung in einer direkten relativen
Quelle kann auch abhängige Tests berücksichtigen: die begrenzt gelesenen
alten und neuen Blobs müssen exakt die Ersetzung dieser einen Importkante
belegen, alle anderen Kanten und Dateien unverändert sein, und die neue
Datei muss im tatsächlichen aktuellen Testgraphen vorkommen. Wenn genau eine
gewöhnliche importfreie Quelle auf Projektebene entfernt und genau eine
verbleibende gewöhnliche Quelle versioniert geändert wurde, können
potenzielle frühere Abhängigkeiten konservativ ausgewählt werden.
Historische Inhalte werden nur als begrenzte unveränderliche Git-Blobs
geprüft, nicht ausgeführt; die veränderte Quelle und aktuelle Quellen
unterstützen hier nur einfache relative Imports. Nur nachweislich
unveränderte importfreie Testdateien mit einem tatsächlichen isolierten
Graphen oder vollständig nachweisbar unveränderte einfache relative
Abhängigkeitsgraphen werden ausgelassen. Dafür müssen alle erreichbaren
Quellen und eindeutigen relativen Pfade in allen Versionen unverändert
sein, der Parser und die einfache Importgrammatik übereinstimmen und
der tatsächliche aktuelle Graph die nachgewiesene zyklusfreie Hülle
bestätigen. Das rekonstruiert den früheren Graphen nicht vollständig. Bei anderen strukturellen Änderungen, externen oder nicht eindeutig
bestimmbaren Eingaben, umgeschriebener Git-Abstammung (Grafts) sowie fehlenden Git-Daten
bleibt der vollständige gewählte Umfang erhalten. Auf Nicht-Unix-Systemen
(z. B. Windows) gilt dieser Rückfall stets. Auch nicht versionierte oder
ignorierte Dateien im Projekt (einschließlich erzeugter Ausgaben) machen
die konservative Einschränkung unanwendbar. `--since auto` nutzt lokal den vorhandenen symbolischen
Remote-Tracking-Verweis `refs/remotes/origin/HEAD`. Bei vertrauenswürdig
vom GitHub-Actions-Launcher bereitgestellten `pull_request`- und
`pull_request_target`-Ereignissen kann die lokal vorhandene exakte Basis-SHA
aus einer begrenzten regulären Ereignisdatei außerhalb des Projekts stammen.
Der lokale Checkout muss der exakten PR-Head-SHA oder einem Commit mit genau
den beiden Eltern Basis und PR-Head entsprechen. Ein reiner Basis-Checkout
(zum Beispiel der Standard von `pull_request_target`), unbekannte CI-Systeme,
fehlende, veränderte oder uneindeutige Daten bewahren den vollständigen
gewählten Umfang (einschließlich Namensfilter). Weder ein Branchname wird
geraten noch wird ein Fetch ausgelöst. Diese Prüfung setzt einen
vertrauenswürdigen stabilen Launcher voraus und ist keine Dateisystem-Sandbox.
`--explain` verlangt `--since` und zeigt bei der Auflistung und der Ausführung
auf stderr den aufgelösten Basis-Commit, den gemeinsamen Vorfahren, die Anzahl
geänderter Pfade, die Anzahl ausgewählter Tests im gefilterten Umfang und die
Auswahlentscheidungen. Mit `--list` bleiben die stabilen Test-IDs auf stdout,
sonst die normale Testausgabe. Die Auswahl ist keine atomare
Momentaufnahme eines gleichzeitig bearbeiteten Projekts.


```phos
test "Ausgabe":
    print(6)
    assert stdout() == "6\n"
```

## Berechtigungen und Lebenszyklus

`permission` ist optional. `permission None` deklariert eine leere Menge.
Eine eingerückte Liste akzeptiert `stdout`, `stderr`, `cli:args`, `network`,
`env:read`, `fs:read`, `fs:write`, `os:exec`, `ffi:c` und `ffi:rs`.
Bei Templates sind ausschließlich `build:def`, `build:templ`, `fs:read`,
`fs:write` und `os:exec` zulässig.
Jeder Eintrag darf nur einmal vorkommen. Diese Angaben gehören zum
API-Vergleich. Sie bilden keine Laufzeit-Sandbox und garantieren keine
vollständige Erfassung transitiver Zugriffe.

`deprecated` enthält einen Hinweis zur Ablösung. Bei einer entfernten
Version gehören `removed` und `migration` zusammen.

```phos
api def twice:
    version "1.0"
    input:
        value Int
    output Int
    errors None
    removed "2.0"
    migration "Verwende double(value)."
```

Pro Name und Version gibt es höchstens einen Eintrag. Ein Name darf
mehrere historische Verträge und höchstens eine aktive Zusage haben.
Historische Verträge benötigen keine passende Implementierung.

## Abfragen im Projekt

Im [Beispielprojekt](../examples/api) liefern diese Befehle die Angaben aus
derselben Quelldatei. Die einfachen Anführungszeichen schützen den
zitierten Projektnamen vor der Shell.

```sh
phos api docs '"api_demo":main'
phos api docs .main:double
phos api docs double --file main.phos --errors
phos api search Verdoppelt --source project --json
phos test main.phos
```

`docs` zeigt den Quellblock mit Beispielen, Tests und Migrationsangaben.
Für öffentliche Namen ohne Vertrag kann die Modulabfrage die Deklaration
anzeigen. `--errors` beschränkt die Ausgabe auf den Fehlertyp.
`search` durchsucht Namen und Dokumentation offline. Die Suchquellen sind
`core`, `stdlib`, `deps` und `project`. Ein Treffer sagt nichts darüber aus,
ob der Name im aufrufenden Modul bereits gebunden ist.

`phos api diff ALT NEU` liest Dateien oder Verzeichnisse. Es vergleicht
aktive Namen, Signaturen, Fehler und deklarierte Berechtigungen. Eine
neue Versionsnummer, andere Formulierungen oder zusätzliche Beispiele
allein ändern das Ergebnis nicht. Der Aufrufer wählt beide Stände.
Der Exitcode ist 0 für gleiche Verträge, 1 für Unterschiede und 2 für
Aufruf- oder Eingabefehler.
