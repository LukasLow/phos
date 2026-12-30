use super::*;

impl Parser<'_> {
    pub(super) fn try_parse_foreign_block(&mut self) -> Result<Option<Expr>, PhosError> {
        let (lang_name, start) = match &self.peek().kind {
            TokenKind::Ident(s) if s == "c" || s == "rs" => (s.clone(), self.bump().span),
            _ => return Ok(None),
        };
        let lang = if lang_name == "c" {
            ForeignLang::C
        } else {
            ForeignLang::Rust
        };

        if !self.eat(&TokenKind::LParen) {
            return Ok(None);
        }
        let mut inputs = Vec::new();
        while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
            let (iname, ispan) = match &self.peek().kind {
                TokenKind::Ident(n) => (n.clone(), self.bump().span),
                _ => return Ok(None),
            };
            let attach = self.try_parse_attach()?;
            let expr = match attach {
                Some((kind, aspan)) => Expr::Attach {
                    expr: Box::new(Expr::Ident(iname, ispan)),
                    kind,
                    span: ispan.merge(aspan),
                },
                None => Expr::Ident(iname, ispan),
            };
            inputs.push(expr);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        if !self.eat(&TokenKind::RParen) {
            return Ok(None);
        }
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let (code, start_line, end_span) = match &self.peek().kind {
            TokenKind::RawForeignBlock { code, start_line } => {
                let c = code.clone();
                let sl = *start_line;
                let sp = self.bump().span;
                (c, sl, sp)
            }
            _ => return Ok(None),
        };

        // Enforce that `c(...)` is ONLY inside `def!c` and `rs(...)` ONLY inside `def!rs`!
        match (lang, self.current_foreign) {
            (ForeignLang::C, Some(ForeignLang::C)) => {}
            (ForeignLang::Rust, Some(ForeignLang::Rust)) => {}
            (ForeignLang::C, _) => {
                return Err(PhosError::new(
                    self.file,
                    start,
                    "`c(...)`-Blöcke sind nur innerhalb einer `def!c`-Funktion erlaubt.",
                )
                .with_hint(
                    "Markiere die Funktion mit `def!c ...:`, um die C-Brücke freizugeben.",
                ));
            }
            (ForeignLang::Rust, _) => {
                return Err(PhosError::new(
                    self.file,
                    start,
                    "`rs(...)`-Blöcke sind nur innerhalb einer `def!rs`-Funktion erlaubt.",
                )
                .with_hint(
                    "Markiere die Funktion mit `def!rs ...:`, um die Rust-Brücke freizugeben.",
                ));
            }
        }

        Ok(Some(Expr::ForeignBlock {
            lang,
            inputs,
            ret,
            code,
            start_line,
            span: start.merge(end_span),
        }))
    }
}
