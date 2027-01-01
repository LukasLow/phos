# Pakete im Projekt

Ein Paket besitzt einen Namen und eigene Abhängigkeiten. Mit `phos mod list`
siehst du die direkten Einträge aus `phos.toml`. Für die verfügbaren Funktionen
und ihre Verträge verwende `phos api search` und `phos api docs`.

## Ein lokales Paket einbinden

Mit `phos mod get ../phos_libs/prim_bit` bindest du ein lokales Paket direkt
aus einem Nachbarordner ein. Den Namen liest Phos aus dessen `phos.toml`.
Bei Bedarf kannst du anschließend im Manifest einen eigenen Alias wählen.
Die folgenden Schritte zeigen dieselbe Zuordnung von Hand.

Lege für dieses Beispiel mit `phos init demo` und `phos init library` zwei
Projekte im selben Ordner an. Ergänze am Ende von `demo/phos.toml` den
folgenden Abschnitt.

```toml
[deps]
numbers = { path = "../library" }
```

Der Pfad beginnt am Manifest. `numbers` ist der lokale Alias des Pakets.
Schreibe in `library/__init__.phos` die Funktion für andere Projekte.

```phos
api module:
    docs:
        summary "Ganze Zahlen verdoppeln."
        example:
            print(double(21))

def double(value Int) -> Int:
    return value * 2
```

Ersetze den Inhalt von `demo/main.phos` durch diesen Aufruf.

```phos
import "numbers" as calc

def main():
    print(calc:double(21))
```

Wechsle nach `demo`. `phos mod list` zeigt den Alias und
`phos run ./main.phos` gibt `42` aus. Ein Verzeichnispaket benötigt
`__init__.phos` als Einstieg. `main.phos` ist für Programme vorgesehen. Lokale Pakete benötigen eine eigene
`phos.toml`. Jedes Paket löst weitere Aliase in seinem eigenen Manifest auf.

Für ein Untermodul wie `library/geometry.phos` lautet der Import
`import "numbers":geometry`. Nur der Alias steht in doppelten
Anführungszeichen. Ein Einzelimport wie `from "numbers" import double`
bindet direkt den Namen `double`.

## Verfügbare Pakete nachschlagen

`phos mod graph` zeigt die aktiven Importe. Mit
`phos api search --source deps --kind module` findest du dokumentierte Module aus deinen Abhängigkeiten.
`phos api docs '"numbers"'` liest den Überblick samt Beispiel und Exporten.
`phos api docs '"numbers":double'` zeigt nur die Funktion. Verwende den
Alias aus dem Manifest auch dann, wenn das Projekt im Code `as calc` nutzt.

Ein geplanter Stdlib-Namensraum wie `web:` hat keine eigene API.
Erst ein eingebundenes Modul wie `web:http` kannst du abfragen.
Ein externes Paket wie `"web_http"` behält seinen eigenen Importpfad.

## Ein Paket aus Git beziehen

Die Form der Quelle ist `host/pfad#paket@version`. Die CLI akzeptiert auch
ein vorangestelltes `https://`.
Ein Beispiel für einen Aufruf mit Platzhaltern ist
`phos mod get example.org/team/tools#database@0.5.0`.
Die CLI akzeptiert auch `@latest` oder eine fehlende Version und sucht dann
den neuesten stabilen SemVer-Tag. Die Version im Manifest ist konkret.
Mit `phos mod update database` aktualisierst du einen vorhandenen Git-Eintrag
über seinen lokalen Alias auf den neuesten stabilen Tag. Das kann eine neue
Hauptversion sein. Prüfe die Änderungen vor der Übernahme.

Für das Beispiel gibt der Git-Tag `database@v0.5.0` den Stand vor.
Im Repository-Stamm ordnet `phos.workspace.toml` die veröffentlichten Paketnamen
relativen Pfaden zu.

```toml
database = "./libs/database"
migrate = "./tools/migrate.phos"
client = "."
```

## Workspace-Abhängigkeiten

In `libs/database/phos.toml` kann ein Paket ein anderes Mitglied desselben
Workspaces über dessen Namen einbinden.

```toml
[deps]
client = "current"
```

Lokal liest Phos den Arbeitsstand einschließlich nicht eingecheckter
Änderungen. Bei einem Download gilt der Commit des anfordernden Pakets.
Phos lädt das Ziel in einen eigenen Store-Eintrag und vermerkt
`quelle#client@current` mit dem vollständigen Commit in `phos.lock`.
Bei mehreren Elternständen enthält dieser Eintrag eine Liste von Commits.
Ein lokaler Arbeitsstand hat keinen reproduzierbaren Pin und bleibt lokal.

## `@current` auf der Kommandozeile

`phos mod get database@current` trägt im Manifest eines Workspace-Mitglieds
`database = "current"` ein. Mit `phos run migrate@current` und
`phos mod install migrate@current` verwendest du das lokale Programm.

Mit einer Git-Quelle wie `example.org/team/tools#migrate@current` lösen
alle drei Befehle einmal den aktuellen Commit des Standardbranches auf.
`phos mod get` schreibt den vollständigen Hash in Manifest und Lockdatei.
Ein erneuter Aufruf kann diesen Pin aktualisieren. `run` und `mod install`
verwenden den Commit für diesen Aufruf und lassen dein Projekt unverändert.
`@latest` wählt dagegen den neuesten stabilen Tag.

Im Manifest braucht jede Git-Quelle eine konkrete Version oder einen
vollständigen Commit. `@current`, `@latest` und fehlende Versionsangaben
an Git-Quellen sind nur auf der Kommandozeile zulässig.

Git verwendet HTTPS. Symlinks und Submodule werden abgelehnt. Die
angeforderte Quelle bleibt auch nach einer Weiterleitung die Paketidentität.
Unter `$PHOS_HOME/external-modules-v0.1/QUELLE/PAKET@vVERSION/COMMIT/`
liegt der Quellbaum in `package/`. Standardmäßig ist `PHOS_HOME` das
Verzeichnis `~/.phos`. Jede Git-Abhängigkeit hat einen eigenen Eintrag.
Pfade in einem Git-Paket müssen innerhalb des geladenen Paketordners bleiben.
Vorhandene, exakt fixierte Kopien in `cache/packages` bleiben lesbar.

Der automatische GC berücksichtigt nach 30 Tagen ohne Nutzung einen
Eintrag zur Löschung. Eine leere Datei `keep` neben `meta.toml` schützt
diesen Commit dauerhaft. Entferne sie, um die Bereinigung wieder zuzulassen.
Bei mehreren Abhängigkeiten gilt das je Eintrag. Für ein vollständig
offline nutzbares Projekt verwende `phos mod vendor`. Ein verschobener Tag
ersetzt nie den Commit in `phos.lock`. Fehlt dieser Commit lokal und auf
dem Server, bricht Phos ab.

Ab Version 1 teilen sich Anforderungen derselben Hauptversion die höchste
angeforderte Version. Bei `0.y.z` mit positivem `y` gilt das je `y`, bei
`0.0.z` je exakter Version. Vorabversionen wie `1.0.0-beta.12` müssen exakt
angegeben werden und bleiben separat.

## Reproduzierbar bauen

Versioniere `phos.toml` und `phos.lock` gemeinsam. Das Lockfile fixiert
Git-Commits auch für indirekte Abhängigkeiten. Bei leerem Cache lädt der
Compiler die festgelegten Commits nach. Ein verschobener Tag ändert einen
gespeicherten Commit nicht.

Für Builds ohne Git-Zugriff bereitet `phos mod vendor` die Quellen vor.
Sobald `vendor/phos/` existiert, nutzen lokale Builds ausschließlich diese
Kopien für Git-Pakete. Führe den Befehl nach Versionswechseln erneut aus.
Lokale Pfadabhängigkeiten bleiben an ihren ursprünglichen Orten. Prüfe vor
dem Einchecken der Kopien die enthaltenen Dateien und ihre Lizenzen.

`phos mod get` liest Git-Objekte und Manifeste. `phos mod install` baut
ein Programm und kann ein vorhandenes ersetzen. `phos run` startet ein
Programm direkt. Nutze dafür nur vertrauenswürdige Quellen.
