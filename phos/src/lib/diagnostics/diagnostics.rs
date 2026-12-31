#[path = "linker.rs"]
mod linker;

pub(crate) use linker::native_linker_diagnostic;

use crate::json_mini::{JsonValue, parse_json};
use crate::span::SourceMap;

#[derive(Debug, Clone)]
pub struct MappedDiagnostic {
    pub level: String,
    pub code: Option<String>,
    pub message: String,
    pub file: String,
    pub line: usize,
    pub col_start: usize,
    pub col_end: usize,
    pub source_line: Option<String>,
    pub labels: Vec<MappedLabel>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MappedLabel {
    pub file: String,
    pub line: usize,
    pub label: String,
    pub source_line: Option<String>,
}

impl MappedDiagnostic {
    pub fn render(&self) -> String {
        let mut out = String::new();
        let kind = match self.level.as_str() {
            "error" => "Fehler",
            "warning" => "Warnung",
            other => other,
        };
        let code_tag = match &self.code {
            Some(c) => format!(" ({c})"),
            None => String::new(),
        };
        if self.file.is_empty() && self.line == 0 {
            out.push_str(&format!("{kind}{code_tag}: {}\n", self.message));
        } else {
            out.push_str(&format!(
                "{kind}{code_tag} [{}:{}]: {}\n",
                self.file, self.line, self.message
            ));
        }
        if let Some(src) = &self.source_line {
            let gutter = format!("{}", self.line);
            out.push_str(&format!("  {} | {}\n", gutter, src));
            let trimmed_start = src.len() - src.trim_start().len();
            let caret_len = src.trim().len().max(1);
            let pad = " ".repeat(gutter.len() + 3 + trimmed_start);
            out.push_str(&format!("{}{}\n", pad, "^".repeat(caret_len)));
        }
        for lbl in &self.labels {
            out.push_str(&format!("  -> {}:{}  {}\n", lbl.file, lbl.line, lbl.label));
            if let Some(src) = &lbl.source_line {
                out.push_str(&format!("       | {}\n", src.trim()));
            }
        }
        for note in &self.notes {
            out.push_str(&format!("  Hinweis: {}\n", note));
        }
        out
    }
}

pub fn map_rustc_stderr(stderr: &str, smap: &SourceMap) -> Vec<MappedDiagnostic> {
    let mut results = Vec::new();
    for raw_line in stderr.lines() {
        let trimmed = raw_line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = parse_json(trimmed) else {
            continue;
        };
        let level = val.get("level").and_then(|v| v.as_str()).unwrap_or("");
        if level != "error" {
            continue;
        }
        let raw_msg = val.get("message").and_then(|v| v.as_str()).unwrap_or("");
        if raw_msg.starts_with("aborting due to") {
            continue;
        }
        let code = val
            .get("code")
            .and_then(|c| c.get("code"))
            .and_then(|c| c.as_str())
            .map(|s| s.to_string());

        let spans = val
            .get("spans")
            .and_then(|s| s.as_array())
            .map(|a| a.as_slice())
            .unwrap_or(&[]);

        let primary = spans
            .iter()
            .find(|s| {
                s.get("is_primary")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false)
            })
            .or_else(|| spans.first());

        let (hl_file, hl_line, col_start, col_end) = match primary {
            Some(sp) => map_span(sp, smap),
            None => (smap.hl_file.clone(), 1, 1, 2),
        };

        let mut labels = Vec::new();
        for sp in spans {
            let is_primary = sp
                .get("is_primary")
                .and_then(|b| b.as_bool())
                .unwrap_or(false);
            let label_text = sp.get("label").and_then(|l| l.as_str()).unwrap_or("");
            if label_text.is_empty() || is_rust_internal_noise(label_text) {
                continue;
            }
            let (l_file, l_line, _, _) = map_span(sp, smap);
            if is_primary && l_file == hl_file && l_line == hl_line {
                let translated = translate_text(label_text);
                if !translated.is_empty() {
                    labels.push(MappedLabel {
                        file: l_file,
                        line: l_line,
                        label: translated,
                        source_line: None,
                    });
                }
            } else {
                let src = smap.hl_line_text(&l_file, l_line).map(|s| s.to_string());
                labels.push(MappedLabel {
                    file: l_file,
                    line: l_line,
                    label: translate_text(label_text),
                    source_line: src,
                });
            }
        }

        let mut notes = Vec::new();
        if let Some(note) = smap.origins.get(&(hl_file.clone(), hl_line)) {
            notes.push(note.clone());
        }
        if let Some(children) = val.get("children").and_then(|c| c.as_array()) {
            for ch in children {
                let clevel = ch.get("level").and_then(|v| v.as_str()).unwrap_or("");
                let cmsg = ch.get("message").and_then(|v| v.as_str()).unwrap_or("");
                if (clevel == "note" || clevel == "help")
                    && !cmsg.is_empty()
                    && !is_rust_internal_noise(cmsg)
                {
                    notes.push(translate_text(cmsg));
                }
            }
        }

        let (headline, extra_hint) = translate_headline(code.as_deref(), raw_msg);
        if let Some(h) = extra_hint {
            notes.push(h);
        }

        let source_line = smap.hl_line_text(&hl_file, hl_line).map(|s| s.to_string());

        results.push(MappedDiagnostic {
            level: level.to_string(),
            code,
            message: headline,
            file: hl_file,
            line: hl_line,
            col_start,
            col_end,
            source_line,
            labels,
            notes,
        });
    }
    results
}

fn is_rust_internal_noise(msg: &str) -> bool {
    let noisy = [
        "`Copy` trait",
        "For more information about this error",
        "Scope<",
        "is borrowed for `'",
        "outlives `'",
        "consider making this binding mutable",
        "consider changing this parameter type",
        "consider cloning the value",
        "ensure that all possible cases",
        "defined here",
        "the matched value is of type",
        "consider introducing a named lifetime parameter",
        "consider restricting type parameter",
        "this function's return type contains a borrowed value",
        "consider using the `'static` lifetime",
        "instead, you are more likely to want to return an owned value",
    ];
    noisy.iter().any(|pat| msg.contains(pat))
}

fn map_span(sp: &JsonValue, smap: &SourceMap) -> (String, usize, usize, usize) {
    let rs_line = sp.get("line_start").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
    if let Some((file, hl_span)) = smap.lookup_line(rs_line) {
        (
            file.to_string(),
            hl_span.line,
            hl_span.col_start,
            hl_span.col_end,
        )
    } else {
        (smap.hl_file.clone(), rs_line, 1, 2)
    }
}

fn translate_headline(code: Option<&str>, raw_msg: &str) -> (String, Option<String>) {
    match code {
        Some("E0382") => (
            format!(
                "Wert nach Besitzübergabe (`!take`) oder Freigabe (`!drop`) erneut verwendet ({})",
                extract_backtick(raw_msg)
            ),
            Some(
                "Nach `!take` oder `!drop` ist diese Variable ungültig. Nutze `!copy`, wenn du eine eigene Kopie behalten willst."
                    .to_string(),
            ),
        ),
        Some("E0505") => (
            format!(
                "Besitz von {} kann nicht per `!take` / `!drop` abgegeben werden, solange noch ein Zugriff aktiv ist",
                extract_backtick(raw_msg)
            ),
            Some(
                "Beende erst die Nutzung der geliehenen Variable oder erstelle eine eigene Kopie mit `!copy`."
                    .to_string(),
            ),
        ),
        Some("E0506") => (
            format!(
                "Wert {} kann nicht geändert werden, solange noch ein Lesezugriff darauf aktiv ist",
                extract_backtick(raw_msg)
            ),
            Some(
                "Beende erst die Nutzung der geliehenen Variable (`other := ...`) oder erstelle eine eigene Kopie mit `!copy`."
                    .to_string(),
            ),
        ),
        Some("E0507") => (
            format!(
                "Besitz kann aus einer ausgeliehenen Variable ({}) nicht per `!take` entnommen werden",
                extract_backtick(raw_msg)
            ),
            Some(
                "Nutze `!copy` für eine eigene Kopie oder verlange `!take` in der Signatur."
                    .to_string(),
            ),
        ),
        Some("E0594") => (
            format!(
                "Unveränderbarer Wert {} kann nicht geändert werden",
                extract_backtick(raw_msg)
            ),
            Some(
                "Für Änderungen wird eine änderbare Bindung oder `!mut` (`self!mut`) benötigt."
                    .to_string(),
            ),
        ),
        Some("E0596") => (
            format!(
                "Variable {} ist unveränderbar und kann nicht mit `!mut` ausgeliehen werden",
                extract_backtick(raw_msg)
            ),
            Some(
                "Lege änderbare Variablen mit `=` (statt `:=`) an oder deklariere den Parameter mit `!mut`."
                    .to_string(),
            ),
        ),
        Some("E0499") => (
            format!(
                "Mehrfacher gleichzeitiger `!mut`-Zugriff auf {}",
                extract_backtick(raw_msg)
            ),
            Some(
                "Ein Wert darf zur selben Zeit nur einmal veränderbar (`!mut`) ausgeliehen werden — auch über Aufgaben in `start:` oder `wait:` hinweg."
                    .to_string(),
            ),
        ),
        Some("E0502") => (
            format!(
                "Gleichzeitiger Lese- und `!mut`-Zugriff auf {}",
                extract_backtick(raw_msg)
            ),
            Some(
                "Während ein Wert veränderbar (`!mut`) ausgeliehen ist, darf er nicht parallel gelesen werden."
                    .to_string(),
            ),
        ),
        Some("E0524") | Some("E0500") => (
            "Daten-Konflikt zwischen Aufgaben in `start:` oder `wait:`".to_string(),
            Some(
                "Zwei Aufgaben greifen gleichzeitig veränderbar auf dieselbe Variable zu (Data Race verhindert)."
                    .to_string(),
            ),
        ),
        Some("E0384") => (
            format!(
                "Feste Bindung {} kann nicht geändert werden",
                extract_backtick(raw_msg)
            ),
            Some(
                "Diese Bindung ist fest (`GROSS` mit `:=`). Nutze einen kleingeschriebenen Namen (`name := ...`), wenn sich der Wert ändern soll."
                    .to_string(),
            ),
        ),
        Some("E0106") => (
            "Unklare Herkunft einer geliehenen Rückgabe (`!read` / `!mut`)".to_string(),
            Some(
                "Bei mehreren geliehenen Parametern kann nicht automatisch bestimmt werden, aus welchem Parameter die geliehene Rückgabe stammt. Gib stattdessen einen eigenen Wert (`!copy` oder owned Rückgabetyp ohne `!read`) zurück."
                    .to_string(),
            ),
        ),
        Some("E0515") => (
            "Geliehene Rückgabe (`!read`) verweist auf eine lokale Variable".to_string(),
            Some(
                "Lokale Variablen werden am Funktionsende freigegeben und können nicht geliehen zurückgegeben werden. Gib den Wert direkt (owned, ohne `!read`) zurück."
                    .to_string(),
            ),
        ),
        Some("E0308") => (
            "Typfehler: Typen passen nicht zusammen".to_string(),
            None,
        ),
        Some("E0004") => (
            format!("Unvollständiges `match`: {}", translate_text(raw_msg)),
            Some("Ergänze die fehlenden Varianten oder einen `_:`-Zweig.".to_string()),
        ),
        Some("E0277") => (
            format!(
                "Typ-Eigenschaft nicht erfüllt: {}",
                translate_text(raw_msg)
            ),
            None,
        ),
        Some("E0425") => (
            format!("Unbekannter Name: {}", translate_text(raw_msg)),
            None,
        ),
        Some("E0599") => (
            format!("Unbekannte Methode: {}", translate_text(raw_msg)),
            Some("Prüfe, ob die Methode für diesen Typ definiert oder das Erweiterungsmodul importiert wurde.".to_string()),
        ),
        _ => (translate_text(raw_msg), None),
    }
}

fn extract_backtick(s: &str) -> String {
    if let Some(start) = s.find('`')
        && let Some(rest) = s.get(start + 1..)
        && let Some(end) = rest.find('`')
    {
        return format!("`{}`", &rest[..end]);
    }
    translate_text(s)
}

pub fn translate_text(input: &str) -> String {
    let mut s = input.to_string();

    let phrases = [
        ("value moved here", "Besitz hier per `!take` übergeben"),
        (
            "value borrowed here after move",
            "hier nach `!take` erneut verwendet",
        ),
        (
            "value used here after move",
            "hier nach `!take` erneut verwendet",
        ),
        (
            "first mutable borrow occurs here",
            "erster `!mut`-Zugriff hier",
        ),
        (
            "second mutable borrow occurs here",
            "zweiter gleichzeitiger `!mut`-Zugriff hier",
        ),
        (
            "first borrow later used by call",
            "erster `!mut`-Zugriff wird in diesem Aufruf noch gebraucht",
        ),
        ("cannot borrow", "ungültiger Zugriff auf"),
        (
            "as mutable more than once at a time",
            "kann nicht mehrfach gleichzeitig mit `!mut` ausgeliehen werden",
        ),
        ("non-exhaustive patterns:", "fehlende Varianten:"),
        ("not covered", "nicht abgedeckt"),
        ("expected `", "erwartet `"),
        ("found `", "gefunden `"),
        ("expected due to this", "aufgrund dieser Angabe erwartet"),
        (
            "expected because of this",
            "aufgrund dieser Angabe erwartet",
        ),
        ("first assignment to", "erste Zuweisung an"),
        (
            "cannot assign twice to immutable variable",
            "feste Bindung (`GROSS` mit `:=`) kann nicht erneut zugewiesen werden",
        ),
        (
            "capture is mutable because of use here",
            "veränderbarer Zugriff im Task erfolgt hier",
        ),
        (
            "first borrow occurs due to use of",
            "erster `!mut`-Zugriff entsteht durch",
        ),
        (
            "second borrow occurs due to use of",
            "zweiter `!mut`-Zugriff entsteht durch",
        ),
        ("in closure", "in einem `task:`-Block"),
        (
            "expected named lifetime parameter",
            "Herkunft der geliehenen Rückgabe (`!read`) ist hier nicht eindeutig",
        ),
        (
            "arguments to this function are incorrect",
            "Argumente für diesen Aufruf passen nicht zur Signatur",
        ),
        (
            "returns a value referencing data owned by the current function",
            "Rückgabe verweist auf lokale Daten dieser Funktion",
        ),
    ];
    for (from, to) in phrases {
        s = s.replace(from, to);
    }

    translate_types(&s)
}

fn translate_types(input: &str) -> String {
    let mut s = input.to_string();
    let replacements = [
        ("`&mut ", "`!mut "),
        ("`i64`", "`Int`"),
        ("`f64`", "`Float`"),
        ("`bool`", "`Bool`"),
        ("`char`", "`Char`"),
        ("`i8`", "`I8`"),
        ("`i16`", "`I16`"),
        ("`i32`", "`I32`"),
        ("`i128`", "`I128`"),
        ("`u8`", "`U8`"),
        ("`u16`", "`U16`"),
        ("`u32`", "`U32`"),
        ("`u64`", "`U64`"),
        ("`u128`", "`U128`"),
        ("`usize`", "`Usize`"),
        ("`f32`", "`F32`"),
        ("`String`", "`Str`"),
        ("`&String`", "`Str`"),
        ("`&str`", "`Str`"),
        ("`()`", "`None`"),
        ("Result<", "Result["),
        ("Option<", "Option["),
        ("Vec<", "List["),
        ("HashMap<", "Map["),
        ("::", "."),
    ];
    for (from, to) in replacements {
        s = s.replace(from, to);
    }
    while let Some(pos) = s.find("`!mut ") {
        let after = &s[pos + 6..];
        if let Some(end) = after.find('`') {
            let ty = &after[..end];
            let replacement = format!("`{ty}!mut`");
            s.replace_range(pos..pos + 6 + end + 1, &replacement);
        } else {
            break;
        }
    }
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' && i + 1 < chars.len() && chars[i + 1] == '&' {
            out.push('`');
            i += 2;
            continue;
        }
        if chars[i] == '>' && out.contains('[') {
            out.push(']');
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}
