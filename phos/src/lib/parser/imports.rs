use super::*;

impl Parser<'_> {
    pub(super) fn parse_module_path(&mut self) -> Result<ModulePath, PhosError> {
        let mut relative_dots = 0usize;
        let mut start_span: Option<Span> = None;
        loop {
            if self.check(&TokenKind::DotDot) {
                let sp = self.bump().span;
                start_span.get_or_insert(sp);
                relative_dots += 2;
            } else if self.check(&TokenKind::Dot) {
                let sp = self.bump().span;
                start_span.get_or_insert(sp);
                relative_dots += 1;
            } else {
                break;
            }
        }

        let mut segments = Vec::new();
        let (root, first_span) = match &self.peek().kind {
            TokenKind::Str(name) if relative_dots == 0 => {
                // Triple-quoted strings carry only a point span in the lexer.
                if self.peek().span.col_end == self.peek().span.col_start + 1
                    || name.is_empty()
                    || name.contains([':', '/', '\\', '"', '\n'])
                {
                    return Err(PhosError::new(
                        self.file,
                        self.peek().span,
                        "Nur den Projektnamen oder Dependency-Alias in Anführungszeichen setzen.",
                    )
                    .with_hint(r#"Beispiel: import "database":client"#));
                }
                (Some(name.clone()), self.bump().span)
            }
            _ => {
                let (first, span) = self.expect_ident("Modulname")?;
                if relative_dots == 0 && first == "std" && self.check(&TokenKind::Colon) {
                    return Err(PhosError::new(
                        self.file,
                        span,
                        "Das Präfix 'std:' ist nicht mehr erlaubt.",
                    )
                    .with_hint("Importiere die Standardbibliothek direkt, z. B. import math:si."));
                }
                segments.push(first);
                (None, span)
            }
        };
        let start = start_span.unwrap_or(first_span);
        let mut end = first_span;

        while self.eat(&TokenKind::Colon) {
            let (seg, seg_span) = self.expect_ident("Untermodul nach `:`")?;
            segments.push(seg);
            end = seg_span;
        }

        Ok(ModulePath {
            root,
            relative_dots,
            segments,
            span: start.merge(end),
        })
    }

    pub(super) fn parse_import(&mut self) -> Result<Vec<ImportDecl>, PhosError> {
        let exported = self.check(&TokenKind::Include);
        let start = self.bump().span;

        // Indented `import:` block
        if self.eat(&TokenKind::Colon) {
            self.expect(&TokenKind::Newline, "Zeilenumbruch nach `import:`")?;
            self.expect(&TokenKind::Indent, "eingerückter `import:`-Block")?;
            let mut decls = Vec::new();
            self.skip_newlines();
            while !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
                let path = self.parse_module_path()?;
                let pspan = path.span;
                let (alias, end) = if self.eat(&TokenKind::As) {
                    let (a, aspan) = self.expect_ident("Alias nach `as`")?;
                    (Some(a), aspan)
                } else {
                    (None, pspan)
                };
                decls.push(ImportDecl {
                    exported,
                    path,
                    alias,
                    span: pspan.merge(end),
                });
                if !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
                    self.expect(&TokenKind::Newline, "Zeilenumbruch im `import:`-Block")?;
                }
                self.skip_newlines();
            }
            self.expect(&TokenKind::Dedent, "Ende des `import:`-Blocks")?;
            if decls.is_empty() {
                return Err(PhosError::new(
                    self.file,
                    start,
                    "`import:`-Block darf nicht leer sein.",
                ));
            }
            return Ok(decls);
        }

        // Single-line `import`: either `import path as alias` or `import path1 path2 ...`
        let first = self.parse_module_path()?;
        if self.eat(&TokenKind::As) {
            let (alias, aspan) = self.expect_ident("Alias nach `as`")?;
            if !self.check(&TokenKind::Newline) && !self.check(&TokenKind::Eof) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "`as` darf nur bei einem einzelnen Import oder im `import:`-Block stehen, nicht in einer Mehr-Import-Zeile.",
                )
                .with_hint("Nutze einen eingerückten `import:`-Block für mehrere Imports mit Alias."));
            }
            let _ = self.eat(&TokenKind::Newline);
            return Ok(vec![ImportDecl {
                exported,
                span: start.merge(aspan),
                path: first,
                alias: Some(alias),
            }]);
        }

        let mut decls = vec![ImportDecl {
            exported,
            span: start.merge(first.span),
            path: first,
            alias: None,
        }];
        while !self.check(&TokenKind::Newline) && !self.check(&TokenKind::Eof) {
            if self.check(&TokenKind::Comma) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Mehrere Module in einer `import`-Zeile werden mit Leerzeichen getrennt, nicht mit Komma.",
                )
                .with_hint("Beispiel: `import http math .types`"));
            }
            if self.check(&TokenKind::As) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "`as` darf nur bei einem einzelnen Import oder im `import:`-Block stehen, nicht in einer Mehr-Import-Zeile.",
                )
                .with_hint("Nutze einen eingerückten `import:`-Block für mehrere Imports mit Alias."));
            }
            let next = self.parse_module_path()?;
            if self.check(&TokenKind::As) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "`as` darf nur bei einem einzelnen Import oder im `import:`-Block stehen, nicht in einer Mehr-Import-Zeile.",
                )
                .with_hint("Nutze einen eingerückten `import:`-Block für mehrere Imports mit Alias."));
            }
            decls.push(ImportDecl {
                exported,
                span: next.span,
                path: next,
                alias: None,
            });
        }
        let _ = self.eat(&TokenKind::Newline);
        Ok(decls)
    }

    pub(super) fn parse_from_import(&mut self) -> Result<FromImportDecl, PhosError> {
        let start = self.expect(&TokenKind::From, "`from`")?.span;
        let path = self.parse_module_path()?;
        let exported = self.eat(&TokenKind::Include);
        if !exported {
            self.expect(&TokenKind::Import, "`import` oder `include`")?;
        }

        if self.check(&TokenKind::Star) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "Wildcard-Imports (`from ... import *`) sind in Phos nicht erlaubt.",
            )
            .with_hint("Importiere stattdessen das Modul (`import mod`) oder liste die Symbole explizit auf (`from mod import a, b`)."));
        }

        let has_parens = self.eat(&TokenKind::LParen);
        let mut symbols = Vec::new();
        let mut end = path.span;

        while !self.check(&TokenKind::Newline) && !self.check(&TokenKind::Eof) {
            if has_parens && self.check(&TokenKind::RParen) {
                break;
            }
            let (name, nspan) = self.expect_ident("Symbolname nach `import`")?;
            let (alias, sym_end) = if self.eat(&TokenKind::As) {
                let (a, aspan) = self.expect_ident("Alias nach `as`")?;
                (Some(a), aspan)
            } else {
                (None, nspan)
            };
            symbols.push(ImportedSymbol {
                name,
                alias,
                span: nspan.merge(sym_end),
            });
            end = sym_end;
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }

        if has_parens {
            end = self.expect(&TokenKind::RParen, "`)`")?.span;
        }
        if symbols.is_empty() {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "Erwartet mindestens einen Symbolnamen nach `from ... import`.",
            ));
        }
        let _ = self.eat(&TokenKind::Newline);
        Ok(FromImportDecl {
            exported,
            path,
            symbols,
            span: start.merge(end),
        })
    }
}
