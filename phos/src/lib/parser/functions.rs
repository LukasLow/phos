use super::*;

impl Parser<'_> {
    pub(super) fn parse_fn(&mut self, signature_only: bool) -> Result<FnDecl, PhosError> {
        let start = if signature_only {
            self.peek().span
        } else {
            self.expect(&TokenKind::Fn, "`def`/`fn`")?.span
        };

        let foreign = if !signature_only && self.eat(&TokenKind::Bang) {
            let (lang_word, lspan) = self.expect_ident("Fremdsprache (`rs` oder `c`)")?;
            match lang_word.as_str() {
                "rs" => Some(ForeignLang::Rust),
                "c" => Some(ForeignLang::C),
                other => {
                    return Err(PhosError::new(
                        self.file,
                        lspan,
                        format!("Unbekannte Fremdsprache `def!{other}`."),
                    )
                    .with_hint("Aktuell unterstützt: `def!c` (C) und `def!rs` (Rust)."));
                }
            }
        } else {
            None
        };

        let (first_name, first_span) = self.expect_ident("Funktionsname")?;
        let (receiver, name, name_span) = if self.check(&TokenKind::Colon)
            && self.peek().span.col_start == first_span.col_end
            && matches!(self.peek_n(1).kind, TokenKind::Ident(_))
        {
            self.bump();
            let (ty_name, _) = self.expect_ident("Typname nach `:`")?;
            self.expect(&TokenKind::Dot, "`.` vor Methodenname")?;
            let (mname, mspan) = self.expect_ident("Methodenname nach `.`")?;
            (Some(vec![first_name, ty_name]), mname, mspan)
        } else if self.eat(&TokenKind::Dot) {
            let (mname, mspan) = self.expect_ident("Methodenname nach `.`")?;
            (Some(vec![first_name]), mname, mspan)
        } else {
            (None, first_name, first_span)
        };

        let generics = self.parse_generics()?;
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();
        while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
            if self.check(&TokenKind::SelfKw) {
                let sspan = self.bump().span;
                let attach_opt = self.try_parse_attach()?;
                let span = attach_opt.map(|(_, s)| sspan.merge(s)).unwrap_or(sspan);
                params.push(Param {
                    name: "self".to_string(),
                    is_self: true,
                    ty: None,
                    attach: attach_opt.map(|(k, _)| k),
                    span,
                });
            } else {
                let (pname, pspan) = self.expect_ident("Parametername")?;
                let ty = self.parse_type()?;
                let attach_opt = match self.try_parse_event_attach("sub", AttachKind::Sub) {
                    Some(attach) => Some(attach),
                    None => self.try_parse_attach()?,
                };
                let end = attach_opt.map(|(_, s)| s).unwrap_or_else(|| ty.span());
                params.push(Param {
                    name: pname,
                    is_self: false,
                    ty: Some(ty),
                    attach: attach_opt.map(|(k, _)| k),
                    span: pspan.merge(end),
                });
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "`)`")?;
        let mut returns = ReturnStyle::Plain;
        let ret = if self.eat(&TokenKind::Arrow) {
            let (ty, style) = self.parse_return_type()?;
            returns = style;
            let attach_opt = self.try_parse_attach()?;
            if returns != ReturnStyle::Plain
                && let Some((_, span)) = attach_opt
            {
                return Err(PhosError::new(
                    self.file,
                    span,
                    "Ein Rückgabetyp mit `||` liefert ein eigenes Ergebnis ohne Attachment.",
                ));
            }
            let span = attach_opt
                .map(|(_, s)| ty.span().merge(s))
                .unwrap_or_else(|| ty.span());
            Some(ReturnType {
                ty,
                attach: attach_opt.map(|(k, _)| k),
                span,
            })
        } else {
            None
        };
        if params.iter().any(|p| p.attach == Some(AttachKind::Sub))
            && (signature_only
                || receiver.is_some()
                || foreign.is_some()
                || !generics.is_empty()
                || params.len() != 1
                || ret.is_some())
        {
            return Err(PhosError::new(
                self.file,
                start,
                "`!sub` verlangt genau einen Parameter in einer freien, nicht-generischen Phos-Funktion ohne Rückgabewert.",
            ));
        }
        if signature_only {
            self.expect(&TokenKind::Newline, "Zeilenende nach Methodensignatur")?;
            return Ok(FnDecl {
                receiver,
                name,
                name_span,
                foreign,
                generics,
                params,
                ret,
                body: vec![],
                span: start,
            });
        }
        self.expect(&TokenKind::Colon, "`:` vor Funktionsrumpf")?;

        let prev_foreign = self.current_foreign;
        self.current_foreign = foreign;
        self.returns = returns;
        let body = self.parse_block()?;
        self.returns = ReturnStyle::Plain;
        self.current_foreign = prev_foreign;

        Ok(FnDecl {
            receiver,
            name,
            name_span,
            foreign,
            generics,
            params,
            ret,
            body,
            span: start,
        })
    }
}
