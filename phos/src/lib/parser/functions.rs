use super::*;

impl Parser<'_> {
    // Permit only an exact direct signature annotation. The ordinary type
    // parser continues rejecting nested/qualified-wide annotations while
    // preserving actual qualified module paths.
    fn parse_direct_signature_type(&mut self, ordinary: bool) -> Result<TypeExpr, PhosError> {
        if ordinary
            && let TokenKind::Ident(name) = &self.peek().kind
            && let Some(kind) = WideIntKind::from_name(name)
            && (matches!(
                self.peek_n(1).kind,
                TokenKind::Bang | TokenKind::Comma | TokenKind::RParen
            ) || (self.peek_n(1).kind == TokenKind::Colon
                && self.peek_n(2).kind == TokenKind::Newline))
        {
            return Ok(kind.ty(self.bump().span));
        }
        self.parse_type()
    }

    /// The one header grammar shared by ordinary parsing and the isolated
    /// signature prepass. A body header consumes its colon, not its body.
    pub(super) fn parse_fn_header(&mut self, signature_only: bool) -> Result<FnDecl, PhosError> {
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
        let ordinary =
            !signature_only && receiver.is_none() && foreign.is_none() && generics.is_empty();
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
                let ty = self.parse_direct_signature_type(ordinary)?;
                let attach_opt = self.try_parse_attach()?;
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
        let ret = if self.eat(&TokenKind::Arrow) {
            let ty = self.parse_direct_signature_type(ordinary)?;
            let attach_opt = self.try_parse_attach()?;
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
        if signature_only {
            self.expect(&TokenKind::Newline, "Zeilenende nach Methodensignatur")?;
        } else {
            self.expect(&TokenKind::Colon, "`:` vor Funktionsrumpf")?;
        }
        Ok(FnDecl {
            receiver,
            name,
            name_span,
            foreign,
            generics,
            params,
            ret,
            body: vec![],
            span: start,
        })
    }

    pub(super) fn parse_fn(&mut self, signature_only: bool) -> Result<FnDecl, PhosError> {
        let mut f = self.parse_fn_header(signature_only)?;
        if signature_only {
            return Ok(f);
        }
        let ordinary = f.receiver.is_none() && f.foreign.is_none() && f.generics.is_empty();
        let params = &f.params;
        let ret = &f.ret;
        let start = f.span;
        let foreign = f.foreign;
        let wide_signature = params
            .iter()
            .any(|p| p.ty.as_ref().and_then(WideIntKind::from_type).is_some())
            || ret
                .as_ref()
                .and_then(|r| WideIntKind::from_type(&r.ty))
                .is_some();
        let prev_foreign = self.current_foreign;
        self.current_foreign = foreign;
        let previous_wide = self.wide_locals;
        let previous_return = self.wide_return;
        self.wide_return = if ordinary && !params.is_empty() {
            ret.as_ref()
                .filter(|r| r.attach.is_none())
                .and_then(|r| WideIntKind::from_type(&r.ty))
        } else {
            None
        };
        self.wide_locals =
            (ordinary && ((params.is_empty() && ret.is_none()) || wide_signature)).then_some(0);
        let body = self.parse_block()?;
        let wide_count = self.wide_locals.unwrap_or(0);
        self.wide_locals = previous_wide;
        self.wide_return = previous_return;
        self.current_foreign = prev_foreign;
        // Preserve the established literal-only count validation per actual
        // function, without trying to recover parser identity from remapped
        // source spans. A standalone signature module gets the separate full
        // body validation once all local signatures are known.
        if wide_count != 0
            && let Err(error) = self.validate_wide_body(&body, wide_count, start)
        {
            self.wide_body_errors.push(error);
        }

        f.body = body;
        Ok(f)
    }
}
