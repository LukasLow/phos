# 13 — Compiler, Profile und Werkzeuge

## Vom Quelltext zum Programm

Der Phos-Compiler ist in Rust geschrieben. Cargo baut die CLI. Für ein
Phos-Programm erzeugt die CLI Rust-Code und ruft `rustc` direkt auf. Das
Programm braucht dafür kein eigenes Cargo-Projekt. Die Rust-Laufzeit von
Phos gehört zum Backend. Sie steht auch ohne externe Stdlib zur Verfügung.

Die folgenden Aufgaben können sich beim Laden weiterer Module wiederholen.

1. Quellen finden, lokale Templates laden und expandieren. Beim Lexen und
   Parsen entstehen die strukturierten Sprachknoten mit Quellpositionen.
2. Aktive `comptime`-Zweige wählen und den Importgraphen aufbauen. Die
   Abhängigkeiten eines Moduls bestimmen, welche Namen und Typen es sieht.
3. Deklarationen, Typen, Einheiten, API-Verträge und Besitzregeln prüfen.
   Der Compiler unterscheidet Zugriffe auf Werte von Modulzugriffen.
4. Rust erzeugen. Das Backend übersetzt eingebetteten C-Code bei Bedarf
   über den C-Compiler und den Archivierer. Der Rust-Compiler übernimmt
   weitere Prüfungen und die native Codeerzeugung. Diagnosen werden, soweit
   möglich, auf Positionen der Phos-Quellen zurückgeführt.

Die [Compilersteuerung](../phos/src/lib/compiler/pipeline.rs) verbindet die
Schritte. Die Verzeichnisse im Compiler gliedern Zuständigkeiten.
Sie definieren keine öffentliche, versionierte IR-Schnittstelle.

## Prüfungen und Artefakte

`phos check` prüft das Ziel ohne abschließendes Linken eines Programms.
`phos emit` zeigt den erzeugten Rust-Code. `phos build` baut ein Programm
für ein Ziel mit eigenem `main`, sonst eine Bibliothek. Mit `-o` lässt sich
das Artefakt an einen gewünschten Pfad ausgeben. `phos run` baut und startet
das ausdrücklich gewählte Programm. Nach `--` folgen dessen Argumente.

Im Entwicklungsprofil lassen sich Bibliotheken einzelner Module
wiederverwenden. Für `prod` fasst das Backend lokale Module in einer
Rust-Übersetzungseinheit zusammen und optimiert den erzeugten Code.
Lokale Programmziele von `build` und `run` nutzen in `prod` standardmäßig
ThinLTO. `--lto off` schaltet es für den jeweiligen Aufruf aus.

Der Compiler berechnet für Funktionen getrennte Fingerprints für Signatur
und Körper. Marker im Cache zeigen, welche Teile sich geändert haben. Die kleinste
wiederverwendbare Rust-Bibliothek im Dev-Build umfasst ein Modul.

Vom Einstieg aus folgt der Compiler den aktiven Importen. Erst nach der
Template-Expansion stehen die verwendeten Module fest. Für die Berechnung
der Fingerprints kann er je Modul eine Aufgabe einplanen. Bei einem großen
Einzelmodul kann er Gruppen von Deklarationen verteilen.

Im Prod-Profil kann der Compiler auch die Rust-Codegenerierung auf die
verwendeten Module verteilen, sobald deren Typen und APIs feststehen.
Er setzt den Rust-Code, die C-Anteile und die Zuordnung zu Phos-Quellzeilen
in der bisherigen Modulreihenfolge zusammen. Für das fertige Bundle bleibt
es bei einem Aufruf von `rustc` zur Übersetzung.

Die verfügbare CPU-Parallelität und die Zahl der Aufgaben begrenzen die
Zahl der Threads. Gleichzeitige Aufträge im selben Prozess teilen sich die
Hilfsthreads. Während des Starts prüft der Scheduler, ob noch Arbeit
für weitere Threads ansteht. Freie Threads übernehmen Aufgaben anderer
Threads. Kleine Eingaben verarbeitet der Aufrufer selbst. Die Ergebnisse
fließen in Quellreihenfolge in den Modulschlüssel ein. Mit `--timings`
laufen beide Schritte seriell, damit die Messung auf dem aufrufenden
Thread alle Phasen erfasst.

## Profile und bedingte Kompilierung

Die explizite Wahl mit `-p` hat Vorrang vor `default_profile` im Manifest.
Fehlt beides, gilt `dev`. Weitere Profilnamen wie `staging` stehen dem
Programm zur Verfügung. Der Name `prod` wählt den optimierten Build.

```phos
import build

def main():
    comptime if build:profile == "dev":
        print("Entwicklung")
    else:
        print(build:profile)
```

`build:OS` und `build:ARCH` beschreiben die Zielplattform. Ein bedingter
Import auf Modulebene zieht nur im gewählten Zweig eine Abhängigkeit nach
sich. Das [Profilbeispiel](../examples/comptime_profile/main.phos) zeigt
eine Auswahl unterschiedlicher Implementierungen.

Produktionsziele stehen im Manifest. `phos prod` baut alle Einträge,
`phos prod app` wählt das folgende Ziel.

```toml
[prod.app]
main = "./main.phos"
output = "./.dist/app"
```

## Verzeichnisse und Wiederverwendung

`PHOS_HOME` legt das Stammverzeichnis fest. Der Standard ist `~/.phos`.
Der Compiler legt die wiederverwendbaren Artefakte in `cache/` ab.
Installierte Programme liegen in `bin/`, falls `PHOS_BIN` keinen anderen
Ort vorgibt. Das Projektverzeichnis allein ändert diese Vorgaben nicht.

Der Compiler erfasst Signaturen und Implementierungen getrennt.
Ein geänderter Funktionskörper kann einen neuen Build des Moduls erfordern,
obwohl sich seine öffentliche Schnittstelle nicht ändert. Eine geänderte
Signatur kann auch abhängige Module betreffen. Profil, Werkzeugversion
und verwendete Abhängigkeiten sind bei der Wiederverwendung relevant.
Eine [API-Differenz](15-api.md) und die Entscheidung über die Gültigkeit
eines Build-Artefakts sind unterschiedliche Prüfungen.

`phos cache info` zeigt Pfad und Größe. `phos cache clean 7d` bereinigt
alte verwaltete Artefakte. `--timings` bei `build` und `check` liefert
Messwerte für den Compiler. `phos bench` misst Programmläufe.

## Lokale Editor-Diagnosen

`phos lsp --stdio` bietet die erste begrenzte Language-Server-Schnittstelle
mit UTF-16-Positionen, versionierten geöffneten Dokumenten und atomaren
Textänderungen. Die vorläufigen Diagnosen verwenden Lexer, Parser und
lokale Prüfungen für gewöhnliche importfreie Module. Nicht sicher
analysierbare Konstrukte wie Vorlagen und Formatstrings erhalten einen
vorläufigen Hinweis statt geratenen Parserfehlern. Aus den beim Start
angegebenen `workspaceFolders` (sonst `rootUri`) bildet der Server einen
begrenzten logischen Graphen relativer Importe zwischen geöffneten
`.phos`-Textpuffern. Unterstützt sind lokale POSIX-Datei-URIs ohne Authority;
Komponenten der längsten passenden Wurzel entscheiden, nicht Zeichenpräfixe.
Ein nicht geöffneter oder nicht synchronisierter Puffer bleibt vorläufig,
keine Aussage über die Datei auf Platte. Mehrdeutigkeiten, Zyklen und
Fehler geöffneter Abhängigkeiten erscheinen am Import; die Diagnosen jedes
neu geprüften Puffers tragen dessen eigene Version. Importierte Module
werden noch nicht vollständig typgeprüft. Maximal 128 Wurzeln und 1024
Importkanten je logischer Wurzel werden berücksichtigt.
Geöffnete Puffer werden nicht auf Platte geschrieben; der Server liest
keine Projektdateien oder ungeöffneten Importe und startet keine Builds.
Die logische Wurzel ist keine Dateisystem-Sandbox. `documentSymbol` gibt eine
flache Syntaxübersicht ausschließlich des angefragten kohärenten geöffneten
Puffers zurück. Funktionen, Methoden, all-/one-Typen und Konstanten verwenden
ihren nachprüfbaren UTF-16-Namensbereich (keinen geratenen Rumpfbereich).
Die Übersicht enthält höchstens 128 Symbole und 512 KiB JSON; bei ungültiger
Syntax, fehlender Synchronisation, ungenauer Position oder Überschreiten
der Analysegrenzen bleibt sie leer. Andere Deklarationsformen ohne sicheren
Namensbereich werden ausgelassen. Der Server berücksichtigt die angegebenen
Symbolarten des Clients; ohne Angabe erscheinen all-Typen als Class statt
des neueren Struct-Symbols. Nicht unterstützte Arten ohne passende Alternative
werden ausgelassen. `hover` gibt nur die exakte einzeilige Quelldeklaration
als Klartext zurück, wenn die Position innerhalb des Namens einer freien
nicht-fremdsprachigen Funktion mit explizitem Rückgabetyp oder einer explizit
typisierten Konstanten liegt. Das ist Syntaxinformation, keine Typprüfung
oder Auflösung von Benutzungsstellen. Ungültige, nicht kohärente oder
nicht eindeutig auflösbare Positionen sowie mehrzeilige oder über 4 KiB lange
Deklarationen erhalten keine Antwortinformation. Nur Clients, die ausdrücklich
Klartextformat angeben, erhalten eine Hover-Fähigkeit und Inhalte. Bei
eindeutiger logischer Wurzel wird am exakten Namen eines gewöhnlichen
freien Aufrufs im importfreien Puffer oder am Member eines direkt
qualifizierten importierten Aufrufs auch die beobachtete gewöhnliche
einzeilige skalare Funktionssignatur mit explizitem Rückgabetyp angezeigt,
wenn der vollständige beobachtete Quell- und Zielgraph bereit ist.
Keine allgemeine Typprüfung, from-Alias-Benutzungsstellen oder Datei-Lektüre.
Bei ausdrücklich angegebener logischer Wurzel liefert `definition` die exakte
Namensposition einer gelesenen gewöhnlichen lokalen `:=`-Bindung oder
formal deklarierten Parameterbindung im selben kohärenten geöffneten Puffer.
Auch das direkt benannte Ziel einer einfachen lokalen `=`-Zuweisung wird
nach erfolgreicher Bindungs- und Änderbarkeitsprüfung aufgelöst; keine
zusammengesetzten Operatoren, Felder, Indizes oder Parameterzuweisungsziele.
Dazu muss dessen logische Datei unter den beobachteten Puffern eindeutig sein.
Der Bindungsprüfer sammelt höchstens 128 positive Nachweise für gewöhnliche
importfreie Module mit freien Funktionen, einfachen skalaren Typen,
Bindungen, einfachen Zuweisungen, Rückgaben und gewöhnlichen `if`-/`elseif`-/`else`-Zweigen.
Jeder Zweig besitzt seinen eigenen lexikalischen Bereich; daraus folgt
keine Aussage über die Erreichbarkeit oder vollständige Datenflussanalyse. Nicht unterstützte Syntax, Prüfungsfehler,
fehlende exakte Namensbereiche und Überschreitung der Grenze ergeben keinen
Treffer. Dies ist keine vollständige Typprüfung. Direkte gewöhnliche
freie Aufrufe mit passender positionaler Stelligkeit werden in diesem
importfreien Modus berücksichtigt, auch vor der Funktionsdeklaration.
Relative Pfade mit `import` oder `include` führen zu eindeutig beobachteten
bereiten Modulen; originale Namen mit `from ... import` oder `from ... include`
zu eindeutigen gewöhnlichen Funktions-, expliziten Konstanten- und einfachen
Typdeklarationen. Ein beobachteter Einstieg mit möglichen Include-Routen,
ein nicht synchronisierter Einstieg oder eine flache Zwischenmoduldatei
verhindert einen geratenen direkten Pfadtreffer. Ungeöffnete Dateien
werden auch dafür nicht gelesen. Direkte gewöhnliche Aufrufe über einfache relative Modulalias- oder from-Importnamen werden
mit getrennten, höchstens 128 Bindungsnachweisen und vollständigem
beobachteten Quell- und Zielgraphen am exakten Member- oder Aliasnamen zu
einer direkt deklarierten freien Funktion mit einfacher skalarer Signatur
und passender positionaler Stelligkeit aufgelöst. Nicht unterstützte
Namenskollisionen, verschachtelte Aufrufargumente, Reexports, Feldnavigation,
Paketauflösung und allgemeine Typ- oder projektweite Referenzanalyse sind
weiterhin ausgeschlossen; ungeöffnete Dateien werden nicht gelesen.
Bei logischer Wurzel steht außerdem manuelles `signatureHelp` an einem
exakt nachgewiesenen positionalen Argument eines gewöhnlichen freien
Aufrufs im importfreien Puffer oder eines qualifizierten direkten
importierten Aufrufs bereit. Aufruf- und Argumentspannen müssen zusammen
mit den tatsächlichen Klammern und Trennzeichen eine vollständige
einzeilige Form belegen. Die beobachtete eindeutige skalare Deklaration
und ihr aktiver Parameter werden ohne allgemeine Typprüfung angezeigt;
keine automatische Auslösung, unvollständigen Aufrufe, from-Aliase oder
lokalen Aufrufe in importierenden Puffern.
`references` liefert bei logischer Wurzel exakte lokale Lese- und
einfache Zuweisungsreferenzen oder direkte gewöhnliche freie Aufrufe
im eindeutigen importfreien Puffer,
wenn alle Bezeichnertoken derselben Schreibweise durch disjunkte
geprüfte lokale Bindungsgruppen vollständig erklärt sind.
Die Identität entsteht aus der tatsächlichen lexikalischen Deklaration,
nicht aus dem Namen; `includeDeclaration` steuert die Ausgabe.
Bei ausgelassenen oder unklaren Verweisen, allgemeinen Funktionswerten und
allgemeiner projektweiter Analyse gibt es keinen Treffer; keine
ungeöffneten Dateien.
`semanticTokens/full` liefert bei logischer Wurzel und explizit kompatibler
Client-Legende nachweisbare Funktions-, Variablen- und Parametertoken,
mit Deklarationsmarkierung und relativen UTF-16-Positionen im eindeutigen
importfreien geöffneten Puffer. Keine Bereichs-/Delta-Anfragen, Typprüfung
oder allgemeine Syntaxfarbgebung.
`prepareRename` und `rename` werden nur bei expliziter Unterstützung
versionsgebundener Dokumentänderungen und der Vorbereitung angeboten.
Nur eine vollständig nachgewiesene lokale Namensgruppe in einem
eindeutigen importfreien Puffer, ohne Namenskollision und nach erneuter
Prüfung des rein internen Änderungsvorschlags. Keine Funktions-, Datei-
oder projektweite Umbenennung, keine automatische Anwendung.
Gewöhnliche direkte Aufrufanweisungen mit atomaren positionalen
Argumenten liefern dieselben begrenzten Referenz- und Signaturnachweise
wie direkte Rückgabe- und Bindungsaufrufe.
`codeAction` bietet ausschließlich eine versionsgebundene Ein-Zeichen-
Korrektur eines nachgewiesenen aktuellen Modulzugriffsfehlers mit
bereitem beobachtetem Abhängigkeitsgraphen und eindeutiger gewöhnlicher
Zielfunktion. Nur bei explizit kompatibler Client-Unterstützung und
passender aktueller Diagnose; keine automatische Anwendung.
`completion` schlägt am exakten Ende einer vorhandenen relativen
Importpfadkomponente ausschließlich passende eindeutig beobachtete
Modul- oder Paketnamen mit bereitem Abhängigkeitsgraphen vor. Die Liste
ist unvollständig. Am exakten Ende des Members eines gewöhnlichen
qualifizierten Aufrufs werden außerdem eindeutige längere gewöhnliche
Funktionsnamen mit passender positionaler Stelligkeit aus dem bereit
beobachteten Zielmodul angeboten. Im importfreien Puffer sind auch
gewöhnliche freie Aufrufpräfixe mit passender Stelligkeit möglich;
die tatsächlichen aktiven lokalen Bindungen schließen verdeckte
Kandidaten aus. Ganze gewöhnliche lokale Wertpräfixe in geradlinigen
Bindungen, einfachen lokalen Zuweisungen und Rückgaben können an
ihrer exakten Token-Endposition sichtbare lokale Deklarationen oder
Parameter vorschlagen (keine Typprüfung). Kein Dateizugriff oder allgemeine
Vervollständigung.

## Weitere Entwicklung

Die [Compiler-Roadmap](compiler-roadmap.md) beginnt mit einem eigenständigen
`phos check` für reine Phos-Projekte. Weitere Ziele sind Selbstübersetzung
und ein zweiter Übersetzungsweg. Für den Backendvergleich sind
dieselben Eingaben, Diagnosen, Programmresultate sowie getrennte Messungen
von kalten und warmen Builds relevant. Der aktuelle Compiler bietet keine
Umschaltung auf einen eigenen LLVM- oder Maschinencode-Generator.
