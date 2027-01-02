use super::*;

impl Parser<'_> {
    pub(super) fn parse_block(&mut self) -> Result<Vec<Stmt>, PhosError> {
        self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")?;
        self.expect(&TokenKind::Indent, "eingerückter Block")?;
        let mut stmts = Vec::new();
        self.skip_newlines();
        while !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
            stmts.push(self.parse_stmt()?);
            if !matches!(
                self.tokens[self.pos - 1].kind,
                TokenKind::Newline | TokenKind::Dedent
            ) && !self.check(&TokenKind::Newline)
            {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Erwartet Zeilenumbruch nach der Anweisung. Nur eine Anweisung pro Zeile.",
                ));
            }
            self.skip_newlines();
        }
        self.expect(&TokenKind::Dedent, "Ende des eingerückten Blocks")?;
        Ok(stmts)
    }

    pub(super) fn parse_stmt(&mut self) -> Result<Stmt, PhosError> {
        if self.in_test && self.word("assert") {
            return self.parse_assert();
        }
        match &self.peek().kind {
            TokenKind::Break => Ok(Stmt::Break {
                span: self.bump().span,
            }),
            TokenKind::Continue => Ok(Stmt::Continue {
                span: self.bump().span,
            }),
            TokenKind::Extern => self.parse_local_extern(),
            TokenKind::Return | TokenKind::Fail => self.parse_return(),
            TokenKind::Comptime => self.parse_comptime_if_stmt(),
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::Match => self.parse_match_stmt(),
            TokenKind::Start | TokenKind::Wait => {
                let keyword = self.bump();
                self.expect(
                    &TokenKind::Colon,
                    "`:` nach reserviertem Schlüsselwort `start` oder `wait`",
                )?;
                let begin = self.pos;
                let tasks = self.parse_block()?;
                // Parentheses suppress newline tokens. Catch a continued
                // expression even though it parsed as a single statement.
                for pair in self.tokens[begin..self.pos].windows(2) {
                    if pair[0].span.line != pair[1].span.line
                        && !matches!(pair[0].kind, TokenKind::Newline | TokenKind::Dedent)
                    {
                        return Err(crate::concurrency_check::multiline(self.file, pair[0].span));
                    }
                }
                let span = keyword.span;
                Ok(if keyword.kind == TokenKind::Start {
                    Stmt::Start { tasks, span }
                } else {
                    Stmt::Wait { tasks, span }
                })
            }
            _ => self.parse_simple_stmt(),
        }
    }

    pub(super) fn parse_local_extern(&mut self) -> Result<Stmt, PhosError> {
        let start = self.bump().span;
        let Some(lang) = self.current_foreign else {
            return Err(PhosError::new(
                self.file,
                start,
                "`extern` ist in einer normalen `def`-Funktion nicht erlaubt.",
            )
            .with_hint("Fremdsprachen-Quellen dürfen nur innerhalb einer `def!c`- oder `def!rs`-Funktion eingebunden werden."));
        };

        let (path, pspan) = match &self.peek().kind {
            TokenKind::Str(s) => {
                let s = s.clone();
                let sp = self.bump().span;
                (s, sp)
            }
            _ => {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Erwartet: Pfad oder Bibliotheksname als String nach `extern` (z. B. `extern \"./checksum.c\"`).",
                ));
            }
        };

        let mut dynamic = false;
        let mut end = pspan;
        if self.eat(&TokenKind::Bang) {
            let (att, aspan) = self.expect_ident("Attachment nach `extern \"...\"!`")?;
            if att == "dynamic" {
                dynamic = true;
                end = aspan;
            } else {
                return Err(PhosError::new(
                    self.file,
                    aspan,
                    format!("Unbekanntes `extern`-Attachment `!{att}`."),
                )
                .with_hint(
                    "Für dynamisches Linken nutze `!dynamic` (z. B. `extern \"sqlite3\"!dynamic`).",
                ));
            }
        }
        let _ = self.eat(&TokenKind::Newline);

        // Enforce path vs !dynamic rules strictly (12-interop.md)
        let is_rel_path = path.starts_with("./") || path.starts_with("../");
        let is_header = path.ends_with(".h");
        if dynamic && is_rel_path {
            return Err(PhosError::new(
                self.file,
                start.merge(end),
                "Relative Dateipfade (`./...`) werden immer statisch eingebettet — `!dynamic` gilt nur für System-Bibliotheken.",
            ));
        }
        if !dynamic && !is_rel_path && !is_header {
            return Err(PhosError::new(
                self.file,
                start.merge(end),
                format!("Unklare `extern`-Quelle `\"{path}\"`."),
            )
            .with_hint(format!(
                "Meinst du eine lokale Datei zum Einbetten (`extern \"./{path}.c\"`) oder dynamisches System-Linken (`extern \"{path}\"!dynamic`)?"
            )));
        }
        if lang == ForeignLang::Rust && !path.ends_with(".rs") {
            return Err(PhosError::new(
                self.file,
                start.merge(end),
                format!(
                    "In `def!rs` können per `extern` nur `.rs`-Dateien eingebunden werden (gefunden: `\"{path}\"`)."
                ),
            ));
        }

        Ok(Stmt::Extern {
            path,
            dynamic,
            span: start.merge(end),
        })
    }

    pub(super) fn parse_return(&mut self) -> Result<Stmt, PhosError> {
        let failure = self.check(&TokenKind::Fail);
        let start = self.bump().span;
        if failure && matches!(self.peek().kind, TokenKind::Eq | TokenKind::ColonEq) {
            return Err(PhosError::new(
                self.file,
                start,
                "`fail` ist ein reserviertes Schlüsselwort und kein Variablenname.",
            ));
        }
        if self.eat(&TokenKind::Newline)
            || self.check(&TokenKind::Dedent)
            || self.check(&TokenKind::Eof)
        {
            if failure {
                return Err(PhosError::new(
                    self.file,
                    start,
                    "Nach `fail` fehlt der Fehlerwert.",
                ));
            }
            return Ok(Stmt::Return {
                wrapped: false,
                value: None,
                span: start,
            });
        }
        let value = self.parse_stmt_expr()?;
        let end = value.span();
        // Lower before type checking so both exits use the existing Result rules
        // for ownership, propagation and conversions.
        let wrapper = match (self.returns, failure) {
            (ReturnStyle::Plain, true) => {
                return Err(PhosError::new(
                    self.file,
                    start,
                    "`fail` benötigt eine Funktion mit `-> Wert || Fehler`.",
                ));
            }
            (_, true) => Some("Err"),
            (ReturnStyle::SplitWithResultValue, false) => Some("Ok"),
            (ReturnStyle::Split, false)
                if crate::errors_opt::is_explicit_err(&value)
                    || crate::errors_opt::is_explicit_ok(&value) =>
            {
                return Err(PhosError::new(
                    self.file,
                    start.merge(end),
                    "Verwende bei `-> Wert || Fehler` direkt `return wert` oder `fail fehler`.",
                ));
            }
            _ => None,
        };
        let value = if let Some(name) = wrapper {
            Expr::Call {
                callee: Box::new(Expr::Ident(name.into(), start)),
                args: vec![CallArg {
                    name: None,
                    span: value.span(),
                    value,
                }],
                span: start.merge(end),
            }
        } else {
            value
        };
        let _ = self.eat(&TokenKind::Newline);
        Ok(Stmt::Return {
            wrapped: wrapper.is_some(),
            value: Some(value),
            span: start.merge(end),
        })
    }
}
