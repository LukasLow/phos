# 12 — Rust und C in Phos-Funktionen

`def!rs` und `def!c` kennzeichnen Funktionen mit eingebettetem Rust- oder C-Code. Der Funktionskopf verwendet Phos-Typen. Aufrufer verwenden die gewöhnliche Aufrufsyntax. Vor und nach einem Fremdblock kann Phos Eingaben prüfen, Ergebnisse umwandeln oder typisierte Fehler zurückgeben.

## Rust einbinden

```phos
def!rs reverse_text(text Str) -> Str:
    return rs(text) -> Str {
        text.chars().rev().collect::<String>()
    }

def main():
    print(reverse_text("Phos"))
```

`rs(text)` nennt die übergebene Variable. `-> Str` beschreibt das Ergebnis des Blocks. Im Beispiel liefert der letzte Rust-Ausdruck den umgekehrten Text `sohP`. Die Umkehrung arbeitet auf Unicode-Skalarwerten. Zusammengesetzte sichtbare Zeichen können aus mehreren solchen Werten bestehen.

Ein Block ohne Ergebnis darf den Rückgabetyp weglassen. Die Übergabe einer veränderbaren Ansicht wirkt auf den ursprünglichen Puffer.

```phos
def!rs clear(items Slice[Int]!mut):
    rs(items) { items.fill(0); }

def main():
    buffer := [1, 2, 3]
    clear(buffer[1..3]!mut)
    print(buffer[0], buffer[1], buffer[2])
```

Ein lesender `Slice[Int]` entspricht hier `&[i64]`, ein schreibender `Slice[Int]!mut` entspricht `&mut [i64]`. Siehe [Ansichten](06-data-types.md).

Für umfangreichere Implementierungen kann innerhalb der Funktion `extern "./text_helper.rs"` stehen. Der Rust-Block ruft dann etwa `text_helper::reverse(text)` auf. Die [Phos-Einstiegsfunktion](../examples/interop/main.phos) und die [zugehörige Rust-Datei](../examples/interop/text_helper.rs) zeigen die Aufteilung. Eine gemeinsame Phos-Signatur genügt für den Übergang zu einer ganzen Rust-Datei.

## C einbinden

```phos
def!c diagonal(width F64, height F64) -> Result[F64, Str]:
    extern "math.h"
    extern "m"!dynamic

    if width < 0.0 or height < 0.0:
        return Err("Negative Seitenlänge")
    value := c(width, height) -> F64 {
        return hypot(width, height);
    }
    return value

def main():
    length := diagonal(3.0, 4.0) || 0.0
    print(length)
```

Das Beispiel setzt einen C-Compiler, das Archivwerkzeug `ar` und eine als `m` linkbare Mathematikbibliothek voraus. Das `return` im C-Block liefert seinen Wert an `value`. Erst das äußere `return` liefert das [Resultat](03-errors.md) an den Phos-Aufrufer.

| Lokale Deklaration | Bedeutung |
|---|---|
| `extern "./checksum.c"` | C-Quelle übersetzen und statisch einbinden |
| `extern "./checksum.h"` | Lokalen Header einbeziehen |
| `extern "./libexample.a"` | Statisches Archiv verwenden |
| `extern "math.h"` | Systemheader einbeziehen |
| `extern "m"!dynamic` | Systembibliothek ausdrücklich dynamisch anfordern |

`extern` steht innerhalb der passenden Fremdfunktion. Die [Modulsyntax](09-modules-stdlib.md) bleibt für Phos-Quellen reserviert. Relative Dateipfade werden vom Quellmodul aus aufgelöst. Die [C-Datei des Beispiels](../examples/interop/checksum.c) enthält eine vollständige externe Funktion.

## Daten an C übergeben

| Phos-Eingabe | Darstellung in C |
|---|---|
| `Int` oder `I64` | `int64_t` |
| `I32`, `U8`, `U64` | `int32_t`, `uint8_t`, `uint64_t` |
| `Usize` | `size_t` |
| `Float` oder `F64` | `double` |
| `F32` | `float` |
| `Bool` | `bool` |
| `Str` | Nullterminierter `const char *` |
| `List[U8]` | `phos_bytes_t` mit `data` und `len` |

Ein eingebettetes Nullbyte kann bei der Umwandlung von `Str` zum C-String einen Laufzeitabbruch auslösen. Für beliebige Bytes eignet sich die Byte-Liste. `len` gibt die Länge an. C-Code darf den Puffer nur bei ausdrücklich schreibender Übergabe ändern und Zeiger auf geliehene Eingaben nicht über den Aufruf hinaus behalten.

Für komplexe Werte wie Varianten oder `Result` sollte der C-Block einen einfachen Status oder Zahlenwert zurückgeben. Die umgebende Phos-Funktion übersetzt ihn in den passenden Phos-Typ.

## Vertrauensgrenze

Der Fremdblock enthält direkt kompilierten nativen Code. Weder die Eingabeliste noch ein Berechtigungseintrag in einer API-Deklaration ist eine Sandbox. Auch importierter Code kann native Funktionen enthalten. Die Verantwortung für korrekte Zeiger, Lebensdauern und Aufrufkonventionen bleibt beim Autor der Fremdfunktion.

## Eine lokale Bibliothek als Rust-Quellen exportieren

`phos rustify ./library.phos -o ./exported` erzeugt ein lokales,
unveröffentlichbares Cargo-Paket aus einer Bibliothek im aktuellen
Host-Prod-Profil. Der Compiler prüft die erzeugte Bibliothek vor der
Ausgabe mit `rustc`. Ein gewöhnlicher Cargo-Aufrufer kann die Quellen
und mitgelieferte Runtime anschließend offline bauen.

Der Export benötigt ein reguläres Projektmanifest ohne Symlink und eine
Bibliothek ohne eigenen `def main()`. Standardmäßig umfasst er nur projektinterne
Module. Mit `--local-library-root ../phos_libs` können ausdrücklich in
`[deps]` deklarierte lokale `path`-Pakete unterhalb einer getrennten
Bibliothekswurzel oder direkt an dieser Wurzel exportiert werden. Jedes
benötigt ein eigenes reguläres `phos.toml` und `__init__.phos`. Die
öffentlichen Modulbindungen folgen
[den Modulregeln](09-modules-stdlib.md): `import` bleibt lokal, ein
`from .helper include name` veröffentlicht den relativen Namen.
Eigene `path`-Abhängigkeiten müssen
ebenfalls unter der gewählten Bibliothekswurzel liegen. Paketpfade sind
relativ zum jeweiligen Besitzer und der deklarierte Graph muss azyklisch
sein; Paketwurzeln dürfen sich nicht überlappen. Ein und dasselbe lokale
Paket kann mehrere Importaliasnamen haben; getrennte Pakete bleiben auch
bei gleichem Manifestnamen getrennt. Export-IDs werden nach Paketpfad
unter der Bibliothekswurzel geordnet und sind keine stabilen Rust-APIs.
Git-/Cache-/Vendor-Auflösung, externe Templates und
Comptime, Stdlib-Abhängigkeiten, native Fremdfunktionen und eingebettete
Dateien sind ausgeschlossen. Maximal 32 externe Pakete, 16 Aliasnamen
pro Besitzer, 128 Paketkanten, 16 Paketkanten Tiefe, 256 Module und
1 MiB pro Eingabedatei; Template-Quellen sind pro Expansion auf 128 begrenzt.
Jede Modulquelle bleibt unter ihrer eigenen Paketwurzel. Auch für die
statische Auflösung von Reexporten werden Moduleinstiege vor dem Lesen
nach derselben Quellregel geprüft. Ändert eine abschließende Registry-
Expansion die zuvor aufgelösten Importbindungen, wird der Export abgelehnt.
Die gewählte Bibliothekswurzel ist keine Dateisystem-Sandbox.
Der Ausgabeordner darf nicht existieren. Die generierte Rust-API ist
experimentell; fatale Laufzeitprüfungen können noch den gesamten aufrufenden
Rust-Prozess beenden. Vertraue der Quelle und ändere den Projektbaum während
des Exports nicht parallel.

`phos-export.json` beschreibt die tatsächlich aufgelösten projektinternen
Importkanten mit Compiler-Quellpositionen, die Inline-Module im gemeinsamen
Rust-Bundle und genau eine separate Runtime als Cargo-Pfadabhängigkeit.
Bei lokalen Bibliotheken identifiziert Inventar-Schema 2 Quellpakete und
deren direkten Aliasnamen getrennt von den beiden Cargo-Paketen. Schema 3
für transitive Paketgraphen führt außerdem die deklarierten Besitzer/Alias/
Ziel-Kanten separat von den tatsächlichen Modulimporten auf. Der Export enthält
die tatsächlich übersetzten externen Phos-Quellen unter `source-packages/`
mit ihrer lokalen LICENSE (Paketdatei, sonst ausdrücklich gewählte
Bibliothekswurzel) und vorhandenen NOTICE, NOTICE.txt und COPYRIGHT. Wenn
Paketwurzel und Bibliothekswurzel denselben Ordner bezeichnen, werden die
Hinweise nur einmal unter `library-root/` abgelegt. Das ist keine Änderung
oder rechtliche Prüfung der Lizenz; die Rechte an Projekt- und
Bibliotheksquellen sowie Bedingungen einer Weitergabe bleiben
Verantwortung des Anwenders. Compiler- und Rust-Version sind nur
Anzeigeinformationen, kein exportiertes Compiler-Toolchain.
Die Quellpfade sind paketbezogen; Positionen stammen aus dem Compiler
(Zeilen können bei Vorlagen Aufrufzeilen sein). Die sortierten Module und
Importe sind bei unverändertem Quelltext und Compiler deterministisch.
Die FNV-1a-Fingerabdrücke sind keine kryptografische Echtheitsprüfung.
Das Inventar ist auf 8192 Importkanten und 1 MiB begrenzt.

Das Wurzel-`Cargo.toml` wird erst nach den übrigen Dateien vollständig in
einer neuen temporären Datei geschrieben und per Hardlink exklusiv
veröffentlicht. Das Dateisystem muss Hardlinks unterstützen. Bei einem
früheren Schreibfehler bleibt gegebenenfalls ein unvollständiger Ordner
ohne Wurzelmanifest; bestehende Pfade werden nicht überschrieben.
Das ist weder eine Garantie gegen Stromausfall noch gegen gleichzeitige
Änderungen am Ausgabeordner. Externe Cargo-Paketgraphen werden nicht exportiert.

## Weitere Entwicklung

Der [Plan für Python und Rust](interop-python-rust.md) beschreibt die
Prüfung separat gebauter Rust-Bibliotheken und beide Aufrufrichtungen
zwischen Python und Phos.
