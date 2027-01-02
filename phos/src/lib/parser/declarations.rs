use super::*;

impl Parser<'_> {
    pub(super) fn parse_contract(
        &mut self,
        contracts: &mut std::collections::BTreeMap<String, Vec<FnDecl>>,
    ) -> Result<(), PhosError> {
        self.expect(&TokenKind::Contract, "`contract`")?;
        let (name, span) = self.expect_ident("Contract-Name")?;
        if matches!(name.as_str(), "Ord" | "Clone")
            || !name.starts_with(char::is_uppercase)
            || contracts.contains_key(&name)
        {
            return Err(PhosError::new(
                self.file,
                span,
                format!("Ungültiger oder bereits belegter Contract `{name}`."),
            ));
        }
        self.expect(&TokenKind::Colon, "`:` nach dem Contract-Namen")?;
        self.skip_newlines();
        self.expect(&TokenKind::Indent, "eingerückter `has:`-Block")?;
        self.skip_newlines();
        if !self.word("has") {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "Ein Contract erwartet einen `has:`-Block.",
            ));
        }
        self.bump();
        self.expect(&TokenKind::Colon, "`:` nach `has`")?;
        self.skip_newlines();
        self.expect(
            &TokenKind::Indent,
            "mindestens eine eingerückte Methodensignatur nach `has:`",
        )?;
        self.skip_newlines();
        let mut methods: Vec<FnDecl> = Vec::new();
        loop {
            if self.check(&TokenKind::Fn) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Schreibe die Methodensignatur unter `has:` ohne `def`.",
                ));
            }
            let method = self.parse_fn(true)?;
            if !method.has_self()
                || method.params.iter().skip(1).any(|p| p.is_self)
                || method.receiver.is_some()
                || !method.generics.is_empty()
                || methods.iter().any(|m| m.name == method.name)
                || !matches!(
                    method.params[0].attach,
                    None | Some(AttachKind::Read | AttachKind::Mut)
                )
            {
                return Err(PhosError::new(
                    self.file,
                    method.span,
                    "Erwartet eindeutige Contract-Methode mit self, self!read oder self!mut",
                ));
            }
            methods.push(method);
            self.skip_newlines();
            if self.eat(&TokenKind::Dedent) {
                break;
            }
        }
        self.skip_newlines();
        self.expect(
            &TokenKind::Dedent,
            "Ende des Contracts nach einem `has:`-Block",
        )?;
        contracts.insert(name, methods);
        Ok(())
    }

    pub(super) fn parse_type_decl(&mut self) -> Result<Item, PhosError> {
        let start = self.expect(&TokenKind::Type, "`type`")?.span;
        let (name, name_span) = self.expect_ident("Typname")?;
        if self.check(&TokenKind::Contract) {
            return Err(PhosError::new(
                self.file,
                start.merge(self.peek().span),
                format!("Veraltete Contract-Deklaration. Verwende `contract {name}:`."),
            )
            .with_hint(
                "Behalte den eingerückten `has:`-Block mit seinen Methodensignaturen bei.",
            ));
        }
        let trimmed = name.strip_prefix('_').unwrap_or(&name);
        if !trimmed
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
        {
            return Err(PhosError::new(
                self.file,
                name_span,
                format!("Typname `{name}` muss mit einem Großbuchstaben beginnen (PascalCase)."),
            )
            .with_hint("In Phos beginnen alle Typnamen (nach optionalem `_`) groß."));
        }
        let generics = self.parse_generics()?;

        if self.check(&TokenKind::Eq) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "Newtypes und Regel-Typen werden in Phos ohne `=` geschrieben.",
            )
            .with_hint(format!(
                "Schreibe `type {name} Basistyp` statt `type {name} = Basistyp`."
            )));
        }

        if let TokenKind::Ident(kind_kw) = &self.peek().kind {
            match kind_kw.as_str() {
                "all" => return self.parse_type_all(start, name, name_span, generics),
                "one" => return self.parse_type_one(start, name, name_span, generics),
                "any" => return self.parse_type_any(start, name),
                _ => {}
            }
        }

        // Newtype or `where`-refined type: `type Name BaseType [where expr]`
        if !generics.is_empty() {
            return Err(PhosError::new(
                self.file,
                name_span,
                format!(
                    "Generische Newtypes (`type {name}[...]`) sind erst ab Kapitel 5b vorgesehen."
                ),
            ));
        }
        let base = self.parse_type()?;
        let mut end = base.span();
        if self.check(&TokenKind::Colon) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                format!("Newtype `{name}` darf keinen eingerückten Block haben."),
            )
            .with_hint(format!(
                "Methoden stehen außerhalb als `def {name}.methode(self, ...):`."
            )));
        }
        let where_clause = if matches!(&self.peek().kind, TokenKind::Ident(w) if w == "where") {
            self.bump();
            let expr = self.parse_expr()?;
            end = expr.span();
            Some(expr)
        } else {
            None
        };
        let _ = self.eat(&TokenKind::Newline);
        if matches!(base, TypeExpr::FnType { .. }) {
            return Ok(Item::Alias(name, base));
        }
        Ok(Item::TypeNewtype(TypeNewtypeDecl {
            name,
            base,
            where_clause,
            span: start.merge(end),
        }))
    }

    pub(super) fn parse_type_all(
        &mut self,
        start: Span,
        name: String,
        name_span: Span,
        generics: Vec<String>,
    ) -> Result<Item, PhosError> {
        let all_span = self.bump().span;
        if !self.eat(&TokenKind::Colon) {
            // Empty signal type: `type Shutdown all`
            if !self.check(&TokenKind::Newline) && !self.check(&TokenKind::Eof) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    format!(
                        "Unerwartetes Token nach `type {name} all`: erwartet `:` oder Zeilenumbruch."
                    ),
                )
                .with_hint("Für Felder schreibe `type Name all:`, für einen leeren Signal-Typ `type Shutdown all`."));
            }
            let _ = self.eat(&TokenKind::Newline);
            return Ok(Item::TypeAll(TypeAllDecl {
                name,
                name_span,
                generics,
                is_empty: true,
                fields: Vec::new(),
                where_clauses: Vec::new(),
                span: start.merge(all_span),
            }));
        }

        self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")?;
        self.expect(&TokenKind::Indent, "eingerückter `type ... all:`-Rumpf")?;

        let mut fields = Vec::new();
        let mut where_clauses = Vec::new();
        self.skip_newlines();
        while !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
            if self.check(&TokenKind::BitAnd) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Phos hat kein `&` für Referenzen.",
                ));
            }
            if self.check(&TokenKind::Fn) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    format!("Methoden gehören nicht in den `type {name} all:`-Block."),
                )
                .with_hint(format!(
                    "Schreibe Methoden außerhalb als `def {name}.methode(self, ...):`."
                )));
            }
            if matches!(&self.peek().kind, TokenKind::Ident(w) if w == "where") {
                self.bump();
                let expr = self.parse_expr()?;
                let _ = self.eat(&TokenKind::Newline);
                where_clauses.push(expr);
            } else {
                let (fname, fspan) = self.expect_ident("Feldname")?;
                if self.check(&TokenKind::Comma) {
                    return Err(PhosError::new(
                        self.file,
                        self.peek().span,
                        format!(
                            "In `type {name} all:` ist immer genau ein Feld pro Zeile erlaubt."
                        ),
                    )
                    .with_hint("Keine gruppierten Zeilen wie `red, green Int` — schreibe jedes Feld in eine eigene Zeile."));
                }
                let ty = self.parse_type()?;
                let attach_opt = self.try_parse_attach()?;
                let default = if self.eat(&TokenKind::Eq) {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                let end = ty.span();
                if !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
                    self.expect(&TokenKind::Newline, "Zeilenumbruch nach Feld")?;
                }
                fields.push(FieldDecl {
                    default,
                    name: fname,
                    ty,
                    attach: attach_opt.map(|(k, _)| k),
                    span: fspan.merge(end),
                });
            }
            self.skip_newlines();
        }
        let end = self.expect(&TokenKind::Dedent, "Block-Ende")?.span;
        Ok(Item::TypeAll(TypeAllDecl {
            name,
            name_span,
            generics,
            is_empty: false,
            fields,
            where_clauses,
            span: start.merge(end),
        }))
    }

    pub(super) fn parse_type_one(
        &mut self,
        start: Span,
        name: String,
        name_span: Span,
        generics: Vec<String>,
    ) -> Result<Item, PhosError> {
        self.bump(); // consume `one`
        self.expect(&TokenKind::Colon, "`:` nach `one`")?;
        self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")?;
        self.expect(&TokenKind::Indent, "eingerückter `type ... one:`-Rumpf")?;

        let mut variants = Vec::new();
        let mut from_errors = Vec::new();
        self.skip_newlines();
        while !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
            if self.check(&TokenKind::From) {
                let start = self.bump().span;
                let ty = self.parse_type()?;
                self.expect(&TokenKind::Newline, "Zeilenumbruch nach Fehlertyp")?;
                from_errors.push(FromErrorDecl {
                    span: start.merge(ty.span()),
                    ty,
                });
                self.skip_newlines();
                continue;
            }
            if self.check(&TokenKind::BitAnd) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Phos hat kein `&` für Referenzen.",
                ));
            }
            if self.check(&TokenKind::Fn) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    format!("Methoden gehören nicht in den `type {name} one:`-Block."),
                )
                .with_hint(format!(
                    "Schreibe Methoden außerhalb als `def {name}.methode(self, ...):`."
                )));
            }
            let (vname, vspan) = self.expect_ident("Varianten-Name")?;
            let vtrimmed = vname.strip_prefix('_').unwrap_or(&vname);
            if !vtrimmed
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase())
            {
                return Err(PhosError::new(
                    self.file,
                    vspan,
                    format!(
                        "Varianten-Name `{vname}` in `{name}` muss groß beginnen (PascalCase)."
                    ),
                ));
            }
            let mut vfields = Vec::new();
            let mut end = vspan;
            if self.eat(&TokenKind::LParen) {
                while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                    let (fname, fspan) = self.expect_ident("Feldname")?;
                    let ty = self.parse_type()?;
                    let fend = ty.span();
                    vfields.push(FieldDecl {
                        name: fname,
                        default: None,
                        attach: self.try_parse_attach()?.map(|a| a.0),
                        ty,
                        span: fspan.merge(fend),
                    });
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                end = self.expect(&TokenKind::RParen, "`)`")?.span;
            }
            if !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
                self.expect(&TokenKind::Newline, "Zeilenumbruch nach Variante")?;
            }
            variants.push(EnumVariant {
                name: vname,
                fields: vfields,
                span: vspan.merge(end),
            });
            self.skip_newlines();
        }
        let end = self.expect(&TokenKind::Dedent, "Block-Ende")?.span;
        Ok(Item::TypeOne(TypeOneDecl {
            name_span,
            from_errors,
            name,
            generics,
            variants,
            span: start.merge(end),
        }))
    }

    pub(super) fn parse_type_any(&mut self, start: Span, name: String) -> Result<Item, PhosError> {
        self.bump(); // consume `any`
        self.expect(&TokenKind::Colon, "`:` nach `any`")?;
        self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")?;
        self.expect(&TokenKind::Indent, "eingerückter `type ... any:`-Rumpf")?;

        let mut flags = Vec::new();
        let mut presets = Vec::new();
        self.skip_newlines();
        while !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
            if self.check(&TokenKind::Fn) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    format!("Methoden gehören nicht in den `type {name} any:`-Block."),
                )
                .with_hint(format!(
                    "Schreibe Methoden außerhalb als `def {name}.methode(self, ...):`."
                )));
            }
            let (entry_name, entry_span) = self.expect_ident("Flag- oder Preset-Name")?;
            let etrimmed = entry_name.strip_prefix('_').unwrap_or(&entry_name);
            if !etrimmed
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase())
            {
                return Err(PhosError::new(
                    self.file,
                    entry_span,
                    format!(
                        "Flag-/Preset-Name `{entry_name}` in `{name}` muss groß beginnen (PascalCase)."
                    ),
                ));
            }
            if self.eat(&TokenKind::ColonEq) {
                let expr = self.parse_expr()?;
                let end = expr.span();
                if !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
                    let _ = self.eat(&TokenKind::Newline);
                }
                presets.push(AnyPreset {
                    name: entry_name,
                    expr,
                    span: entry_span.merge(end),
                });
            } else {
                if !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
                    let _ = self.eat(&TokenKind::Newline);
                }
                flags.push(AnyFlag {
                    name: entry_name,
                    span: entry_span,
                });
            }
            self.skip_newlines();
        }
        let end = self.expect(&TokenKind::Dedent, "Block-Ende")?.span;
        if flags.len() > 64 {
            return Err(PhosError::new(
                self.file,
                start.merge(end),
                format!(
                    "`type {name} any:` unterstützt maximal 64 Einzel-Flags (gefunden: {}).",
                    flags.len()
                ),
            ));
        }
        Ok(Item::TypeAny(TypeAnyDecl {
            name,
            flags,
            presets,
            span: start.merge(end),
        }))
    }
}
