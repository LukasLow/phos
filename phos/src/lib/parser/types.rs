use super::*;

impl Parser<'_> {
    // Pub/sub markers are intentionally recognized only by the caller that
    // knows the syntactic context, not by generic ownership attachments.
    pub(super) fn try_parse_event_attach(
        &mut self,
        word: &str,
        kind: AttachKind,
    ) -> Option<(AttachKind, Span)> {
        if self.check(&TokenKind::Bang)
            && matches!(&self.peek_n(1).kind, TokenKind::Ident(name) if name == word)
        {
            let bang = self.bump().span;
            let name = self.bump().span;
            Some((kind, bang.merge(name)))
        } else {
            None
        }
    }

    pub(super) fn try_parse_attach(&mut self) -> Result<Option<(AttachKind, Span)>, PhosError> {
        if !self.check(&TokenKind::Bang) {
            return Ok(None);
        }
        let bang_span = self.bump().span;
        let (word, span) =
            self.expect_ident("Attachment (`mut`, `take`, `copy`, `read`, `drop`)")?;
        let kind = match word.as_str() {
            "mut" => AttachKind::Mut,
            "take" => AttachKind::Take,
            "copy" => AttachKind::Copy,
            "read" => AttachKind::Read,
            "drop" => AttachKind::Drop,
            _ => {
                return Err(PhosError::new(
                    self.file,
                    span,
                    format!("Unbekanntes Attachment `!{word}`."),
                )
                .with_hint("Erlaubt sind: `!mut`, `!take`, `!copy`, `!read`, `!drop`."));
            }
        };
        Ok(Some((kind, bang_span.merge(span))))
    }

    // A qualified type is module:Type. A variant adds .Variant.
    // Keep consuming a dotted type here because declaration parsing is
    // speculative and would otherwise discard the targeted diagnostic.
    pub(super) fn qualified_path(
        &mut self,
        first: String,
        start: Span,
        pattern: bool,
    ) -> Result<(Vec<String>, Span, Option<Span>), PhosError> {
        let mut path = vec![first];
        let mut end = start;
        let mut first_dot = None;
        let mut final_colon = None;
        loop {
            let dot = self.check(&TokenKind::Dot);
            let colon = self.check(&TokenKind::Colon)
                && self.peek().span.col_start == end.col_end
                && self.peek().span.line == self.peek_n(1).span.line
                && self.peek().span.col_end == self.peek_n(1).span.col_start
                && matches!(self.peek_n(1).kind, TokenKind::Ident(_));
            if !dot && !colon {
                break;
            }
            let separator = self.bump().span;
            final_colon = colon.then_some(separator);
            let (seg, span) = self.expect_ident("Pfadsegment")?;
            if path.len() == 1 && dot {
                first_dot = Some(start.merge(span));
            }
            path.push(seg);
            end = span;
        }
        let max_segments = if pattern { 3 } else { 2 };
        // The Rust container is a type only. Both separators must be
        // colons, even though the AST stores only the path components.
        let rust_container = !pattern
            && first_dot.is_none()
            && final_colon.is_some()
            && crate::copyability::is_std_vec_deque(&path);
        if path.len() > max_segments && !rust_container {
            return Err(PhosError::new(
                self.file,
                start.merge(end),
                "Zu viele Pfadsegmente. Verwende den lokalen Importnamen.",
            ));
        }
        if pattern
            && path.len() == 3
            && let Some(separator) = final_colon
        {
            return Err(PhosError::new(
                self.file,
                separator,
                "Varianten werden mit einem Punkt ausgewählt.",
            )
            .with_hint("Schreibe Typ.Variante oder modul:Typ.Variante."));
        }
        Ok((path, end, first_dot))
    }

    // Both spellings share one ABI, including in callback and method signatures.
    pub(super) fn parse_return_type(&mut self) -> Result<(TypeExpr, ReturnStyle), PhosError> {
        let success = self.parse_type()?;
        if !self.eat(&TokenKind::PipePipe) {
            return Ok((success, ReturnStyle::Plain));
        }
        let failure = self.parse_type()?;
        if matches!(self.peek().kind, TokenKind::PipePipe | TokenKind::BitOr) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "Nach `||` ist genau ein Fehlertyp erlaubt.",
            )
            .with_hint("Verbinde mehrere Ursachen in einem `one`-Typ mit `from`."));
        }
        let style = if crate::errors_opt::is_result_type(&success).is_some() {
            ReturnStyle::SplitWithResultValue
        } else {
            ReturnStyle::Split
        };
        let span = success.span().merge(failure.span());
        Ok((
            TypeExpr::Named {
                path: vec!["Result".into()],
                args: vec![success, failure],
                span,
            },
            style,
        ))
    }

    pub(super) fn parse_type(&mut self) -> Result<TypeExpr, PhosError> {
        if self.check(&TokenKind::BitAnd) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "Phos hat kein `&` für Referenzen.",
            ));
        }
        if self.check(&TokenKind::Fn) {
            let start = self.bump().span;
            self.expect(&TokenKind::LParen, "`(` nach `fn` im Typ")?;
            let mut params = Vec::new();
            while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                params.push(self.parse_type()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let mut end = self.expect(&TokenKind::RParen, "`)`")?.span;
            let ret = if self.eat(&TokenKind::Arrow) {
                let (r, _) = self.parse_return_type()?;
                end = r.span();
                Some(Box::new(r))
            } else {
                None
            };
            let ty = TypeExpr::FnType {
                params,
                ret,
                span: start.merge(end),
            };
            return self.parse_optional(ty);
        }

        let (first, start) = self.expect_ident("Typname")?;
        let (path, mut end, first_dot) = self.qualified_path(first, start, false)?;
        if let Some(span) = first_dot {
            self.dotted_paths.push(ModuleDot {
                span,
                module: path[0].clone(),
                member: path[1].clone(),
            });
        }
        let mut args = Vec::new();
        if self.check(&TokenKind::Lt) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "In Phos werden generische Typen mit `[...]` statt `<...>` geschrieben.",
            )
            .with_hint("Beispiel: `Result[Str, IoErr]` oder `List[Int]`."));
        }
        if self.eat(&TokenKind::LBracket) {
            while !self.check(&TokenKind::RBracket) && !self.check(&TokenKind::Eof) {
                args.push(self.parse_type()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            end = self.expect(&TokenKind::RBracket, "`]`")?.span;
        }
        let ty = TypeExpr::Named {
            path,
            args,
            span: start.merge(end),
        };
        self.parse_optional(ty)
    }

    pub(super) fn parse_optional(&mut self, mut ty: TypeExpr) -> Result<TypeExpr, PhosError> {
        while self.check(&TokenKind::Question) {
            let qspan = self.bump().span;
            let span = ty.span().merge(qspan);
            ty = TypeExpr::Optional {
                inner: Box::new(ty),
                span,
            };
        }
        Ok(ty)
    }
}
