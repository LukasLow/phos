use std::collections::HashMap;
use std::fmt;

/// 1-based line and column span in a `.phos` source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    pub line: usize,
    pub col_start: usize,
    pub col_end: usize,
}

impl Span {
    pub fn new(line: usize, col_start: usize, col_end: usize) -> Self {
        Self {
            line,
            col_start,
            col_end: col_end.max(col_start + 1),
        }
    }

    pub fn point(line: usize, col: usize) -> Self {
        Self::new(line, col, col + 1)
    }

    pub fn merge(self, other: Span) -> Span {
        if self.line == other.line {
            Span::new(
                self.line,
                self.col_start.min(other.col_start),
                self.col_end.max(other.col_end),
            )
        } else {
            self
        }
    }
}

/// Maps generated `.rs` 1-based lines back to original `.phos` file & span (supports multi-file prod bundles!).
#[derive(Debug, Clone, Default)]
pub struct SourceMap {
    pub origins: HashMap<(String, usize), String>,
    pub hl_file: String,
    pub rs_file: String,
    pub sources: HashMap<String, String>,
    pub line_map: HashMap<usize, (String, Span)>,
}

impl SourceMap {
    pub fn new(
        hl_file: impl Into<String>,
        hl_source: impl Into<String>,
        rs_file: impl Into<String>,
    ) -> Self {
        let f = hl_file.into();
        let mut sources = HashMap::new();
        sources.insert(f.clone(), hl_source.into());
        Self {
            origins: HashMap::new(),
            hl_file: f,
            rs_file: rs_file.into(),
            sources,
            line_map: HashMap::new(),
        }
    }

    pub fn add_origins(&mut self, file: &str, program: &crate::ast::Program) {
        for (&line, note) in &program.origins {
            self.origins.insert((file.to_owned(), line), note.clone());
        }
    }

    pub fn add_source(&mut self, hl_file: impl Into<String>, hl_source: impl Into<String>) {
        self.sources.insert(hl_file.into(), hl_source.into());
    }

    pub fn record(&mut self, rs_line: usize, hl_span: Span) {
        if hl_span.line > 0 {
            self.line_map
                .insert(rs_line, (self.hl_file.clone(), hl_span));
        }
    }

    pub fn record_for_file(&mut self, rs_line: usize, hl_file: &str, hl_span: Span) {
        if hl_span.line > 0 {
            self.line_map
                .insert(rs_line, (hl_file.to_string(), hl_span));
        }
    }

    pub fn lookup_line(&self, rs_line: usize) -> Option<(&str, Span)> {
        if let Some((f, s)) = self.line_map.get(&rs_line) {
            return Some((f.as_str(), *s));
        }
        (1..rs_line)
            .rev()
            .find_map(|l| self.line_map.get(&l).map(|(f, s)| (f.as_str(), *s)))
    }

    pub fn hl_line_text(&self, file: &str, line: usize) -> Option<&str> {
        if line == 0 {
            return None;
        }
        self.sources.get(file)?.lines().nth(line - 1)
    }
}

/// A Phos frontend diagnostic (lexer/parser/validator) rendered calmly in Phos style.
#[derive(Debug, Clone)]
pub struct PhosError {
    pub file: String,
    pub span: Span,
    pub message: String,
    pub hint: Option<String>,
}

impl PhosError {
    pub fn new(file: impl Into<String>, span: Span, message: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            span,
            message: message.into(),
            hint: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn render(&self, source: &str) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Fehler [{}:{}:{}]: {}\n",
            self.file, self.span.line, self.span.col_start, self.message
        ));
        if let Some(line_text) = source.lines().nth(self.span.line.saturating_sub(1)) {
            let gutter = format!("{}", self.span.line);
            out.push_str(&format!("  {} | {}\n", gutter, line_text));
            let pad = " ".repeat(gutter.len() + 3 + self.span.col_start.saturating_sub(1));
            let len = self.span.col_end.saturating_sub(self.span.col_start).max(1);
            out.push_str(&format!("{}{}\n", pad, "^".repeat(len)));
        }
        if let Some(hint) = &self.hint {
            out.push_str(&format!("  Hinweis: {}\n", hint));
        }
        out
    }
}

impl fmt::Display for PhosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}",
            self.file, self.span.line, self.span.col_start, self.message
        )
    }
}

impl std::error::Error for PhosError {}
