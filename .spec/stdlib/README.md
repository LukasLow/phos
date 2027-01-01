# Phos-Standardbibliothek

Der [Index](.index/) enthält **45 Libs und 339 mögliche Module**. Er ist eine
Sammlung von Ideen. Namen, Zuschnitte und Zuordnungen können sich während der
Entwicklung ändern. Die folgenden Themenüberschriften dienen nur der Übersicht.
Sie kommen in keinem Importpfad vor.

## Lib und Modul

| Schreibweise | Bedeutung |
| --- | --- |
| [`web:`](.index/web/+self.toml) | Die Lib ist ein Namensraum. Sie stellt selbst keine API bereit. |
| [`web:http`](.index/web/http.toml) | `http` ist ein Modul der Lib `web:`. |
| `web:http:request` | Möglicher API-Eintrag des Moduls. |

Wenn das Modul implementiert ist, lädt `import web:http` es unter dem Namen
`http`. Ein Aufruf lautet dann etwa `http:request(...)`. Die Abfrage
`phos api docs web:http` liest die Dokumentation aus den Phos-Quellen.
Die [Importregeln](../09-modules-stdlib.md) und die [API-Syntax](../15-api.md)
beschreiben den Übergang von der Planung zum ausführbaren Modul.

### Eingebaute Module

Die Lib [`core:`](.index/core/+self.toml) bündelt Compiler-Hooks und Intrinsics.
Ihr erstes Modul [`core:compute`](.index/core/compute.toml) verarbeitet einzelne
U64-Werte. Seine [API-Verträge](../../phos/src/lib/compiler/compute.phos)
gehören zum Compiler und sind auch ohne installierte Stdlib verfügbar.
`phos api search --source core core:compute` listet die eingebauten Funktionen.

Die geplante Lib [`compute:`](.index/compute/+self.toml) beschreibt
datenparallele Berechnungen mit Vektoren, Puffern und Geräten.
[`prim:bit`](.index/prim/bit.toml) kann die eingebauten Operationen etwa
für Bitlängen, Zweierpotenzen und geprüfte Rotationen verwenden.

## Vom externen Paket zum Kern

Phos liefert einen kleinen stabilen Kern mit. Weitere Bibliotheken werden
im eigenen Repository [phos_libs](https://github.com/LukasLow/phos_libs)
entwickelt. Die Paketnamen folgen dem Muster `gruppe_modul`. Alle Pakete
liegen direkt im Repo-Stamm. Zum Beispiel lädt `import "web_http" as http`
das Paket aus `web_http/__init__.phos`. Der Gruppenname dient der Orientierung.
Bei einer Aufnahme in den Kern legen wir den endgültigen Importpfad gemeinsam
fest, etwa `web:http`. Jedes Paket hat einen eigenen
Einstieg, Tests und versionierte Git-Tags. Über `phos mod get` und
`phos mod update` lässt sich ein Paket zuerst in realen Projekten erproben.

Die [Queue im Projektstamm](../../QUEUE.md) führt höchstens drei gleichzeitige
Aufnahmen mit jeweils einem verlinkten PR. Jeder neue Ordner und jede Datei
unter `stdlib/` werden vorab gemeinsam festgelegt. Der Aufnahme-PR
erklärt, warum das Modul in den Kern gehört und welche Abhängigkeiten es braucht.

## Qualitätskriterien für die Aufnahme

### Umfang am Index prüfen

Vor der Umsetzung legen wir fest, welche Aufgaben Anwender mit dem Modul
vollständig lösen können sollen. Dazu vergleichen wir das Paket mit der
Beschreibung der Lib in `+self.toml`, dem Modulentwurf im [Index](.index/)
und den benachbarten Modulen. Mit `phos api search` prüfen wir, was es schon
gibt. Fehlt ein Indexeintrag, halten wir den vorgeschlagenen Zuschnitt und
die Abgrenzung zu bestehenden APIs im Aufnahme-PR fest.

Der PR ordnet jede Aufgabe aus dem Index einer Entscheidung zu. Das gilt
auch für Typen, Methoden, Fehler, Konstanten, Traits, Templates und Ideen
unter `[ideas.*]`. Einträge mit derselben Aufgabe können gemeinsam bewertet
werden. Ergänzungen aus realen Anwendungen und dem Bibliotheksvergleich
nehmen wir in dieselbe Übersicht auf.

| Entscheidung | Nachweis im Aufnahme-PR |
| --- | --- |
| Abgedeckt | Öffentlicher API-Pfad und ausführbarer Test für die Aufgabe |
| Anders gelöst | Beispiel mit der Phos-API und Begründung für die Abweichung |
| Bereits vorhanden | Verweis auf die zuständige API und Beispiel für das Zusammenspiel |
| Zurückgestellt oder ausgeschlossen | Begründung und Auswirkung auf die unterstützten Anwendungsfälle |

Der Index bleibt veränderbar. Entscheidend ist, dass alle zugesagten
Anwendungsfälle durchgängig funktionieren. Fehlt dafür ein Schritt, bleibt
das Modul in `phos_libs`. Beispielsweise belegt ein erfolgreicher HTTP-GET
allein weder den Umgang mit Zeitlimits noch die Freigabe einer Verbindung
nach einem Abbruch.

### Standardbibliotheken und Community-Projekte vergleichen

Für jede Aufgabe vergleichen wir passende Standardbibliotheken, etwa aus
Go, Rust und Python, und suchen gezielt nach Community-Bibliotheken, die
das Problem besser lösen. Wir prüfen am selben Beispiel, wie viel Code
typische Aufrufe brauchen, welche Voreinstellungen gelten, wie Fehler
erkennbar sind und wer Speicher und andere Ressourcen freigibt. Je nach
Aufgabe zählen auch Streaming, Abbruch, Plattformgrenzen und Laufzeit.

Der PR nennt die verglichenen Projekte mit Version oder Commit und verlinkt
die konkrete API. Er zeigt am Beispiel, welche Idee wir übernehmen, an
Phos anpassen oder verwerfen und warum. Finden wir keine passende
Community-Referenz, halten wir das kurz fest. Referenzimplementierungen
bleiben auf Tests und Messungen beschränkt.

### Verhalten und Integration nachweisen

- Jede öffentliche API beschreibt in der Phos-Quelle Eingaben, Ergebnisse,
  Fehler, Berechtigungen und Besitzregeln. Wo relevant gehören Einheiten,
  Größenlimits, Überlaufverhalten sowie Zeit- und Speicherbedarf dazu.
- Ausführbare Tests decken die vereinbarten Aufgaben, Fehlerwege, leere,
  große und ungültige Eingaben sowie Grenzwerte ab. Wo möglich prüfen wir
  die Ergebnisse gegen Normdaten oder ein unabhängiges Referenzmodell.
  Zufallstests müssen sich mit demselben Startwert wiederholen lassen.
- Bei Ressourcen prüfen wir auch Teilfehler und Abbruch. Jede übernommene
  Ressource muss auf jedem Ausführungspfad genau einmal freigegeben werden.
- Ein Mehrdateiprogramm nutzt das Modul über seinen öffentlichen Import.
  Wir prüfen die Exporte und `phos api docs`, führen `phos check` aus und
  testen das Programm, das Modul und seine betroffenen Verbraucher in
  beiden Profilen (Dev und Prod).

### Messungen in `.dev/`

Vergleichsprogramme, Referenzdaten und Messhilfen liegen im jeweiligen
`.dev/`, etwa `stdlib/web/http/.dev/`. Der gesamte Unterbaum bleibt beim
Einbetten und bei der normalen Modulsuche außen vor. Prüfhilfen dürfen
versioniert werden. Lokale Messausgaben gehören unter `.dev/results/`.

Für zeitkritische Funktionen vergleichen wir Phos mit Go und gegebenenfalls
einer schnelleren Community-Bibliothek. Vor der Messung prüfen wir bei
gleichen Eingaben die Ergebnisse und Fehlerfälle. Wir messen Laufzeit,
Allokationen und Spitzenspeicher für typische und große Eingaben. Der PR
nennt Befehle, Plattform, Werkzeugversionen, Profil, Eingabegrößen und
Streuung. So lassen sich die Messungen nach Compileränderungen wiederholen.

Die Aufnahme setzt voraus, dass der Umfang abgeglichen ist, alle zugesagten
Aufgaben nachgewiesen sind und die betroffenen Tests bestehen. Der PR
dokumentiert die Messergebnisse, bekannte Grenzen und die Gründe für
Abweichungen von den Referenzen.

### Ein gemeinsames HTTP-Modul

Der Entwurf sieht für HTTP/1.1, HTTP/2 und HTTP/3 den gemeinsamen Import
`web:http` vor. Client und Server wählen automatisch eine beidseitig
unterstützte Version. HTTP/3 setzt verfügbares QUIC und einen geeigneten
Endpunkt voraus. Wenn der Verbindungsaufbau scheitert, bleiben HTTP/2
und HTTP/1.1 mögliche Alternativen. Eine bereits übertragene Anfrage
mit möglichen Nebenwirkungen darf dabei nicht blind wiederholt werden.
Die gewählte Version soll zur Diagnose sichtbar sein. Die früheren
Vorschläge `web:http2` und `web:http3` sind in `web:http` aufgegangen.
`web:quic` bleibt ein eigener Vorschlag für die Transportschicht.

## Geplante Libs und Module

Die erste Spalte verlinkt die Beschreibung der Lib. In der letzten Spalte
stehen die Modulnamen relativ zur Lib. Ein Klick öffnet den jeweiligen
TOML-Entwurf. Die sechs Plattformordner unter `bindings:` sind Untergruppen
derselben Lib. So ergibt `macos:window` den Pfad `bindings:macos:window`.

### Grundlagen und Daten

| Lib | Bereich | Anzahl | Module |
| --- | --- | ---: | --- |
| [`core:`](.index/core/+self.toml) | Eingebaute Compiler-Hooks und Intrinsics | 1 | [`compute`](.index/core/compute.toml) |
| [`prim:`](.index/prim/+self.toml) | Bitoperationen, Byte-Reihenfolge und Zahlenbereiche | 3 | [`bit`](.index/prim/bit.toml), [`endian`](.index/prim/endian.toml), [`limits`](.index/prim/limits.toml) |
| [`data:`](.index/data/+self.toml) | Sammlungen und Datenstrukturen | 17 | [`access`](.index/data/access.toml), [`array`](.index/data/array.toml), [`bisect`](.index/data/bisect.toml), [`deque`](.index/data/deque.toml), [`graph`](.index/data/graph.toml), [`handlemap`](.index/data/handlemap.toml), [`iter`](.index/data/iter.toml), [`linked_list`](.index/data/linked_list.toml), [`list`](.index/data/list.toml), [`map`](.index/data/map.toml), [`metadata`](.index/data/metadata.toml), [`ranges`](.index/data/ranges.toml), [`set`](.index/data/set.toml), [`transducer`](.index/data/transducer.toml), [`tree`](.index/data/tree.toml), [`tuple`](.index/data/tuple.toml), [`zipper`](.index/data/zipper.toml) |
| [`algo:`](.index/algo/+self.toml) | Algorithmen und Suche | 5 | [`complexity`](.index/algo/complexity.toml), [`graph`](.index/algo/graph.toml), [`pathfind`](.index/algo/pathfind.toml), [`search`](.index/algo/search.toml), [`sort`](.index/algo/sort.toml) |
| [`text:`](.index/text/+self.toml) | Zeichenketten und Unicode | 10 | [`diff`](.index/text/diff.toml), [`encoding`](.index/text/encoding.toml), [`format`](.index/text/format.toml), [`i18n`](.index/text/i18n.toml), [`pretty`](.index/text/pretty.toml), [`regex`](.index/text/regex.toml), [`search`](.index/text/search.toml), [`string`](.index/text/string.toml), [`textedit`](.index/text/textedit.toml), [`unicode`](.index/text/unicode.toml) |
| [`math:`](.index/math/+self.toml) | Mathematik und numerische Verfahren | 15 | [`bigint`](.index/math/bigint.toml), [`complex`](.index/math/complex.toml), [`currency`](.index/math/currency.toml), [`decimal`](.index/math/decimal.toml), [`factor`](.index/math/factor.toml), [`geometry`](.index/math/geometry.toml), [`graph`](.index/math/graph.toml), [`matrix`](.index/math/matrix.toml), [`numerics`](.index/math/numerics.toml), [`random`](.index/math/random.toml), [`rational`](.index/math/rational.toml), [`special_bessel`](.index/math/special_bessel.toml), [`special_erf`](.index/math/special_erf.toml), [`special_gamma`](.index/math/special_gamma.toml), [`special_orthogonal`](.index/math/special_orthogonal.toml) |
| [`time:`](.index/time/+self.toml) | Zeit, Kalender und Zeitzonen | 4 | [`clock`](.index/time/clock.toml), [`datetime`](.index/time/datetime.toml), [`duration`](.index/time/duration.toml), [`zone`](.index/time/zone.toml) |
| [`units:`](.index/units/+self.toml) | Einheiten und Maße | 9 | [`distance`](.index/units/distance.toml), [`electricity`](.index/units/electricity.toml), [`energy`](.index/units/energy.toml), [`geo`](.index/units/geo.toml), [`mass`](.index/units/mass.toml), [`pressure`](.index/units/pressure.toml), [`speed`](.index/units/speed.toml), [`temperature`](.index/units/temperature.toml), [`time`](.index/units/time.toml) |
| [`hash:`](.index/hash/+self.toml) | Hashfunktionen und Prüfsummen | 12 | [`adler`](.index/hash/adler.toml), [`cityhash`](.index/hash/cityhash.toml), [`crc`](.index/hash/crc.toml), [`djb2`](.index/hash/djb2.toml), [`fnv`](.index/hash/fnv.toml), [`ginger`](.index/hash/ginger.toml), [`jenkins`](.index/hash/jenkins.toml), [`murmur`](.index/hash/murmur.toml), [`sdbm`](.index/hash/sdbm.toml), [`siphash`](.index/hash/siphash.toml), [`wyhash`](.index/hash/wyhash.toml), [`xxhash`](.index/hash/xxhash.toml) |

### Dateien, Formate und Ein- und Ausgabe

| Lib | Bereich | Anzahl | Module |
| --- | --- | ---: | --- |
| [`io:`](.index/io/+self.toml) | Datenströme | 1 | [`stream`](.index/io/stream.toml) |
| [`fs:`](.index/fs/+self.toml) | Dateisystem und Pfade | 7 | [`file`](.index/fs/file.toml), [`find`](.index/fs/find.toml), [`glob`](.index/fs/glob.toml), [`mmap`](.index/fs/mmap.toml), [`path`](.index/fs/path.toml), [`tempfile`](.index/fs/tempfile.toml), [`watch`](.index/fs/watch.toml) |
| [`archive:`](.index/archive/+self.toml) | Archive und Kompression | 6 | [`compression`](.index/archive/compression.toml), [`gzip`](.index/archive/gzip.toml), [`seven_zip`](.index/archive/seven_zip.toml), [`tar`](.index/archive/tar.toml), [`zip`](.index/archive/zip.toml), [`zstd`](.index/archive/zstd.toml) |
| [`codec:`](.index/codec/+self.toml) | Binärdaten als Text | 7 | [`base32`](.index/codec/base32.toml), [`base64`](.index/codec/base64.toml), [`base64url`](.index/codec/base64url.toml), [`base85`](.index/codec/base85.toml), [`hex`](.index/codec/hex.toml), [`quoted_printable`](.index/codec/quoted_printable.toml), [`uuencode`](.index/codec/uuencode.toml) |
| [`format:`](.index/format/+self.toml) | Datenformate und Konfiguration | 8 | [`config`](.index/format/config.toml), [`csv`](.index/format/csv.toml), [`ini`](.index/format/ini.toml), [`json`](.index/format/json.toml), [`spec`](.index/format/spec.toml), [`toml`](.index/format/toml.toml), [`yaml`](.index/format/yaml.toml), [`zon`](.index/format/zon.toml) |
| [`serialize:`](.index/serialize/+self.toml) | Serialisierung und Kennungen | 7 | [`binary`](.index/serialize/binary.toml), [`flatbuffers`](.index/serialize/flatbuffers.toml), [`msgpack`](.index/serialize/msgpack.toml), [`protobuf`](.index/serialize/protobuf.toml), [`serialization`](.index/serialize/serialization.toml), [`thrift`](.index/serialize/thrift.toml), [`uuid`](.index/serialize/uuid.toml) |
| [`markup:`](.index/markup/+self.toml) | Auszeichnungssprachen und Vorlagen | 6 | [`html`](.index/markup/html.toml), [`markdown`](.index/markup/markdown.toml), [`pod`](.index/markup/pod.toml), [`richtext`](.index/markup/richtext.toml), [`template`](.index/markup/template.toml), [`xml`](.index/markup/xml.toml) |
| [`document:`](.index/document/+self.toml) | Dokumentenformate | 4 | [`convert`](.index/document/convert.toml), [`docx`](.index/document/docx.toml), [`epub`](.index/document/epub.toml), [`odt`](.index/document/odt.toml) |
| [`db:`](.index/db/+self.toml) | Datenspeicher und Abfragen | 7 | [`cache`](.index/db/cache.toml), [`database`](.index/db/database.toml), [`kvstore`](.index/db/kvstore.toml), [`orm`](.index/db/orm.toml), [`redis`](.index/db/redis.toml), [`sql`](.index/db/sql.toml), [`table`](.index/db/table.toml) |

### Netzwerk und Dienste

| Lib | Bereich | Anzahl | Module |
| --- | --- | ---: | --- |
| [`web:`](.index/web/+self.toml) | Webprotokolle und Ressourcen | 8 | [`cookie`](.index/web/cookie.toml), [`http`](.index/web/http.toml), [`mime`](.index/web/mime.toml), [`quic`](.index/web/quic.toml), [`sse`](.index/web/sse.toml), [`uri`](.index/web/uri.toml), [`url`](.index/web/url.toml), [`websocket`](.index/web/websocket.toml) |
| [`net:`](.index/net/+self.toml) | Netzwerk und Transport | 8 | [`ip`](.index/net/ip.toml), [`multicast`](.index/net/multicast.toml), [`nic`](.index/net/nic.toml), [`packet`](.index/net/packet.toml), [`socket`](.index/net/socket.toml), [`tcp`](.index/net/tcp.toml), [`udp`](.index/net/udp.toml), [`unixsocket`](.index/net/unixsocket.toml) |
| [`proto:`](.index/proto/+self.toml) | Anwendungsprotokolle | 14 | [`dns`](.index/proto/dns.toml), [`ftp`](.index/proto/ftp.toml), [`imap`](.index/proto/imap.toml), [`jmap`](.index/proto/jmap.toml), [`ldap`](.index/proto/ldap.toml), [`mail`](.index/proto/mail.toml), [`mqtt`](.index/proto/mqtt.toml), [`ntp`](.index/proto/ntp.toml), [`pop3`](.index/proto/pop3.toml), [`proxy`](.index/proto/proxy.toml), [`rpc`](.index/proto/rpc.toml), [`smtp`](.index/proto/smtp.toml), [`snmp`](.index/proto/snmp.toml), [`ssh`](.index/proto/ssh.toml) |
| [`security:`](.index/security/+self.toml) | Authentifizierung, Zugriffsrechte und Transportsicherheit | 11 | [`acl`](.index/security/acl.toml), [`auth`](.index/security/auth.toml), [`cert`](.index/security/cert.toml), [`jwt`](.index/security/jwt.toml), [`keyring`](.index/security/keyring.toml), [`oauth`](.index/security/oauth.toml), [`password`](.index/security/password.toml), [`ratelimit`](.index/security/ratelimit.toml), [`tls`](.index/security/tls.toml), [`totp`](.index/security/totp.toml), [`webauth`](.index/security/webauth.toml) |
| [`crypto:`](.index/crypto/+self.toml) | Kryptografische Verfahren | 12 | [`aead`](.index/crypto/aead.toml), [`certificate`](.index/crypto/certificate.toml), [`cipher`](.index/crypto/cipher.toml), [`digest`](.index/crypto/digest.toml), [`kdf`](.index/crypto/kdf.toml), [`kex`](.index/crypto/kex.toml), [`mac`](.index/crypto/mac.toml), [`noise`](.index/crypto/noise.toml), [`pqc`](.index/crypto/pqc.toml), [`publickey`](.index/crypto/publickey.toml), [`rng`](.index/crypto/rng.toml), [`sign`](.index/crypto/sign.toml) |
| [`service:`](.index/service/+self.toml) | Hintergrunddienste in Anwendungen | 0 | Noch kein Modul benannt |
| [`dist:`](.index/dist/+self.toml) | Verteilte Ausführung | 6 | [`actor`](.index/dist/actor.toml), [`broker`](.index/dist/broker.toml), [`cluster`](.index/dist/cluster.toml), [`isolate`](.index/dist/isolate.toml), [`parallel`](.index/dist/parallel.toml), [`supervisor`](.index/dist/supervisor.toml) |

### System und Ausführung

| Lib | Bereich | Anzahl | Module |
| --- | --- | ---: | --- |
| [`os:`](.index/os/+self.toml) | Betriebssystem und Prozesse | 11 | [`clipboard`](.index/os/clipboard.toml), [`env`](.index/os/env.toml), [`management`](.index/os/management.toml), [`notification`](.index/os/notification.toml), [`poll`](.index/os/poll.toml), [`process`](.index/os/process.toml), [`service`](.index/os/service.toml), [`session`](.index/os/session.toml), [`shell`](.index/os/shell.toml), [`signal`](.index/os/signal.toml), [`user`](.index/os/user.toml) |
| [`mem:`](.index/mem/+self.toml) | Speicherverwaltung | 9 | [`align`](.index/mem/align.toml), [`allocator`](.index/mem/allocator.toml), [`layout`](.index/mem/layout.toml), [`ownership`](.index/mem/ownership.toml), [`pin`](.index/mem/pin.toml), [`refcount`](.index/mem/refcount.toml), [`safety`](.index/mem/safety.toml), [`weak`](.index/mem/weak.toml), [`weakref`](.index/mem/weakref.toml) |
| [`async:`](.index/async/+self.toml) | Asynchrone Ausführung | 5 | [`coroutine`](.index/async/coroutine.toml), [`eventloop`](.index/async/eventloop.toml), [`flow`](.index/async/flow.toml), [`future`](.index/async/future.toml), [`scheduler`](.index/async/scheduler.toml) |
| [`sync:`](.index/sync/+self.toml) | Threads und Synchronisation | 7 | [`atomic`](.index/sync/atomic.toml), [`cell`](.index/sync/cell.toml), [`channel`](.index/sync/channel.toml), [`pool`](.index/sync/pool.toml), [`queue`](.index/sync/queue.toml), [`stm`](.index/sync/stm.toml), [`thread`](.index/sync/thread.toml) |
| [`compute:`](.index/compute/+self.toml) | Datenparallele Berechnungen | 6 | [`buffer`](.index/compute/buffer.toml), [`gpu`](.index/compute/gpu.toml), [`kernel`](.index/compute/kernel.toml), [`shader`](.index/compute/shader.toml), [`simd`](.index/compute/simd.toml), [`tensor`](.index/compute/tensor.toml) |
| [`native:`](.index/native/+self.toml) | Anbindung nativer Bibliotheken | 6 | [`libc`](.index/native/libc.toml), [`libcurl`](.index/native/libcurl.toml), [`libgit2`](.index/native/libgit2.toml), [`openssl`](.index/native/openssl.toml), [`sqlite`](.index/native/sqlite.toml), [`tinycc`](.index/native/tinycc.toml) |
| [`bindings:`](.index/bindings/+self.toml) | Gemeinsame Schnittstellen und Plattformadapter | 7 | [`window`](.index/bindings/window.toml), [`android:window`](.index/bindings/android/window.toml), [`browser:window`](.index/bindings/browser/window.toml), [`ios:window`](.index/bindings/ios/window.toml), [`linux:window`](.index/bindings/linux/window.toml), [`macos:window`](.index/bindings/macos/window.toml), [`windows:window`](.index/bindings/windows/window.toml) |

### Anwendungen und Oberflächen

| Lib | Bereich | Anzahl | Module |
| --- | --- | ---: | --- |
| [`app:`](.index/app/+self.toml) | Anwendungsaufbau und Lebenszyklus | 5 | [`config`](.index/app/config.toml), [`frame`](.index/app/frame.toml), [`lifecycle`](.index/app/lifecycle.toml), [`native`](.index/app/native.toml), [`webview`](.index/app/webview.toml) |
| [`cli:`](.index/cli/+self.toml) | Terminal und Kommandozeile | 3 | [`console`](.index/cli/console.toml), [`terminal`](.index/cli/terminal.toml), [`tui`](.index/cli/tui.toml) |
| [`ui:`](.index/ui/+self.toml) | Benutzeroberflächen und Eingabe | 4 | [`chart`](.index/ui/chart.toml), [`easing`](.index/ui/easing.toml), [`gui`](.index/ui/gui.toml), [`input`](.index/ui/input.toml) |
| [`media:`](.index/media/+self.toml) | Audio, Bilder, Farben und Schriften | 4 | [`audio`](.index/media/audio.toml), [`color`](.index/media/color.toml), [`font`](.index/media/font.toml), [`image`](.index/media/image.toml) |

### Sprache und Entwicklung

| Lib | Bereich | Anzahl | Module |
| --- | --- | ---: | --- |
| [`code:`](.index/code/+self.toml) | Sprachwerkzeuge und Metaprogrammierung | 44 | [`annotation`](.index/code/annotation.toml), [`ast`](.index/code/ast.toml), [`closure`](.index/code/closure.toml), [`codegen`](.index/code/codegen.toml), [`compile_time`](.index/code/compile_time.toml), [`context`](.index/code/context.toml), [`contextmanager`](.index/code/contextmanager.toml), [`contract`](.index/code/contract.toml), [`dataclass`](.index/code/dataclass.toml), [`defer`](.index/code/defer.toml), [`delegation`](.index/code/delegation.toml), [`dispatch`](.index/code/dispatch.toml), [`drop`](.index/code/drop.toml), [`embed`](.index/code/embed.toml), [`enumeration`](.index/code/enumeration.toml), [`error`](.index/code/error.toml), [`functor`](.index/code/functor.toml), [`immutable`](.index/code/immutable.toml), [`interpreter`](.index/code/interpreter.toml), [`lazy`](.index/code/lazy.toml), [`lexer`](.index/code/lexer.toml), [`lint`](.index/code/lint.toml), [`logic`](.index/code/logic.toml), [`macro`](.index/code/macro.toml), [`metatable`](.index/code/metatable.toml), [`objectfile`](.index/code/objectfile.toml), [`observation`](.index/code/observation.toml), [`observer`](.index/code/observer.toml), [`option`](.index/code/option.toml), [`overload`](.index/code/overload.toml), [`parser`](.index/code/parser.toml), [`pattern`](.index/code/pattern.toml), [`phos`](.index/code/phos.toml), [`propertywrapper`](.index/code/propertywrapper.toml), [`quotation`](.index/code/quotation.toml), [`reflection`](.index/code/reflection.toml), [`singleton`](.index/code/singleton.toml), [`tie`](.index/code/tie.toml), [`trait`](.index/code/trait.toml), [`typeclass`](.index/code/typeclass.toml), [`typing`](.index/code/typing.toml), [`varargs`](.index/code/varargs.toml), [`variant`](.index/code/variant.toml), [`wasm`](.index/code/wasm.toml) |
| [`build:`](.index/build/+self.toml) | Build-Prozesse und Pakete | 10 | [`artifact`](.index/build/artifact.toml), [`autoload`](.index/build/autoload.toml), [`lockfile`](.index/build/lockfile.toml), [`migration`](.index/build/migration.toml), [`module`](.index/build/module.toml), [`package`](.index/build/package.toml), [`plugin`](.index/build/plugin.toml), [`target`](.index/build/target.toml), [`versioning`](.index/build/versioning.toml), [`virtualenv`](.index/build/virtualenv.toml) |
| [`dev:`](.index/dev/+self.toml) | Entwicklung und Diagnose | 11 | [`debug`](.index/dev/debug.toml), [`doc`](.index/dev/doc.toml), [`ffi`](.index/dev/ffi.toml), [`hotload`](.index/dev/hotload.toml), [`instrument`](.index/dev/instrument.toml), [`logging`](.index/dev/logging.toml), [`metric`](.index/dev/metric.toml), [`profiling`](.index/dev/profiling.toml), [`sandbox`](.index/dev/sandbox.toml), [`script`](.index/dev/script.toml), [`tracing`](.index/dev/tracing.toml) |
| [`test:`](.index/test/+self.toml) | Tests und Benchmarks | 3 | [`assert`](.index/test/assert.toml), [`benchmark`](.index/test/benchmark.toml), [`mock`](.index/test/mock.toml) |

### Fachgebiete

| Lib | Bereich | Anzahl | Module |
| --- | --- | ---: | --- |
| [`bio:`](.index/bio/+self.toml) | Biologische Daten | 3 | [`align`](.index/bio/align.toml), [`genome`](.index/bio/genome.toml), [`sequence`](.index/bio/sequence.toml) |
| [`chem:`](.index/chem/+self.toml) | Chemie | 3 | [`molecule`](.index/chem/molecule.toml), [`periodic`](.index/chem/periodic.toml), [`reaction`](.index/chem/reaction.toml) |
| [`econ:`](.index/econ/+self.toml) | Geld und Finanzmodelle | 2 | [`finance`](.index/econ/finance.toml), [`money`](.index/econ/money.toml) |
| [`phy:`](.index/phy/+self.toml) | Physik | 5 | [`cosmology`](.index/phy/cosmology.toml), [`mechanics`](.index/phy/mechanics.toml), [`quantum`](.index/phy/quantum.toml), [`relativity`](.index/phy/relativity.toml), [`thermo`](.index/phy/thermo.toml) |
| [`stat:`](.index/stat/+self.toml) | Statistik und Datenanalyse | 3 | [`dataframe`](.index/stat/dataframe.toml), [`formula`](.index/stat/formula.toml), [`statistics`](.index/stat/statistics.toml) |

## Offene Zuordnungen

Alle Vorschläge liegen jetzt unter [`.index/`](.index/). Ein Eintrag
im Index belegt keinen Platz in der Queue und sagt nichts über die
Verfügbarkeit eines Moduls aus.

- `+self.toml` beschreibt eine Lib oder Untergruppe. Frühere Vorschläge für
  Funktionen, Typen und weitere Inhalte auf dieser Ebene stehen unter
  `[ideas.…]`. Bei Bedarf ordnen wir sie später einem Modul zu.
  [`service:`](.index/service/+self.toml) ist ein Beispiel dafür.
- Eine Moduldatei wie [`web/http.toml`](.index/web/http.toml) sammelt
  mögliche Inhalte. Sobald ein Modul entsteht, beschreiben seine
  `api`- und `docs`-Blöcke die tatsächliche Schnittstelle.
- [`prim:bit`](.index/prim/bit.toml) und [`text:string`](.index/text/string.toml)
  sind im Index vorgesehen. Das frühere Modul `byte` hat noch keinen eigenen
  Eintrag. Seine Zuordnung bleibt offen.
- `build:` bezeichnet hier eine geplante Lib. Das bereits eingebaute
  `import build` für die [Build-Konfiguration](../13-backends-tooling.md)
  bleibt davon unabhängig.

Drei Namen wurden für Phos vorläufig angepasst.

| Früherer Pfad | Vorschlag | Grund |
| --- | --- | --- |
| `archive:7z` | [`archive:seven_zip`](.index/archive/seven_zip.toml) | Modulnamen dürfen nicht mit einer Ziffer anfangen. |
| `code:comptime` | [`code:compile_time`](.index/code/compile_time.toml) | `comptime` ist ein Schlüsselwort. |
| `code:enum` | [`code:enumeration`](.index/code/enumeration.toml) | `enum` ist ein Schlüsselwort. |
