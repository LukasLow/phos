# Pakete im Projekt

Ein Paket besitzt einen Namen und eigene Abhängigkeiten. Mit `phos mod list`
siehst du die direkten Einträge aus `phos.toml`. Für die verfügbaren Funktionen
und ihre Verträge verwende `phos api search` und `phos api docs`.

## Ein lokales Paket einbinden

Mit `phos mod get ../phos_libs` bindest du ein lokales Paket direkt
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
Ein externes Modul wie `"phos_libs":web_http` behält seinen eigenen Importpfad.

## Ein Paket aus Git beziehen

Mit `phos mod get example.org/team/database@0.5.0` wählst du den Tag
`v0.5.0`. Die CLI akzeptiert auch ein vorangestelltes `https://`.
Der letzte Pfadteil ist der voreingestellte Alias. Mit
`phos mod update database` aktualisierst du ihn auf den neuesten stabilen
Tag, auch über eine Hauptversion hinweg.

## Eine Bibliothek pro Repository

Die `phos.toml` im Stamm benennt das Projekt. Die Datei `__init__.phos`
kann Module aus Unterordnern unter einem kurzen Namen anbieten.

```phos
include .lib:net_ip
include .lib:web_http as http
```

Für das Projekt `phos_libs` funktionieren damit `import "phos_libs":net_ip as ip`
und `from "phos_libs" import http`. Der ursprüngliche Pfad wie
`"phos_libs":lib:web_http` bleibt gültig. Die Module teilen sich eine
Version und brauchen untereinander keine Einträge in `[deps]`.

Beim Laden aus Git bleiben Dateien und Ordner mit führendem Punkt auf
allen Ebenen außerhalb des Stores. Lokale Phos-Tests unter `.tests/` führt
`phos test .` mit aus. Programme unter `cmd/` bleiben installierbar.

## Mehrere Programme installieren

Lege etwa `cmd/server.phos` und `cmd/client/__init__.phos` an. Beide
enthalten eine eigene Funktion `def main():`. Jeder Aufruf wählt ein Programm.

```sh
phos run . --bin cmd:server
phos mod install . --bin cmd:client
phos mod install example.org/team/tools@1.2.3 --bin cmd:server
phos mod install example.org/team/tools@1.2.3 --bin cmd:client
```

Die Programme heißen `server` und `client` und liegen in `PHOS_BIN`.
Bei einer Git-Quelle ohne `--bin` dient `main.phos` als Einstieg, ersatzweise
`__init__.phos`. Ein Import führt die Funktion `main` nicht aus.

## Git-Version auswählen

Mit einer Git-Quelle wie `example.org/team/tools@current` lösen
`phos mod get`, `phos run` und `phos mod install` den Standardbranch einmal auf.
`phos mod get` schreibt den vollständigen Hash in Manifest und Lockdatei.
Ein erneuter Aufruf kann diesen Pin aktualisieren. `run` und `mod install`
verwenden den Commit für diesen Aufruf und lassen dein Projekt unverändert.
`@latest` wählt dagegen den neuesten stabilen Tag.

Im Manifest braucht jede Git-Quelle eine konkrete Version oder einen
vollständigen Commit. `@current`, `@latest` und fehlende Versionsangaben
an Git-Quellen sind nur auf der Kommandozeile zulässig.

Git verwendet HTTPS. Symlinks und Submodule werden abgelehnt. Die
angeforderte Quelle bleibt auch nach einer Weiterleitung die Paketidentität.
Unter `$PHOS_HOME/external-modules-v0.1/QUELLE/@vVERSION/COMMIT/`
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
