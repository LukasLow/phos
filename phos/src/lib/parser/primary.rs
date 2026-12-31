use super::*;

impl Parser<'_> {
    pub(super) fn parse_postfix(&mut self) -> Result<Expr, PhosError> {
        let primary_start = self.pos;
        let mut expr = self.parse_primary()?;
        loop {
            if let Expr::Ident(ref mod_name, mspan) = expr
                && self.check(&TokenKind::Colon)
                && self.peek().span.col_start == mspan.col_end
                && self.peek_n(1).span.col_start == self.peek().span.col_end
                && matches!(self.peek_n(1).kind, TokenKind::Ident(_))
            {
                self.bump();
                let (member, fspan) = self.expect_ident("Modul-Element")?;
                let span = mspan.merge(fspan);
                expr = Expr::ModuleAccess {
                    module: mod_name.clone(),
                    member,
                    span,
                };
            } else if self.eat(&TokenKind::Dot) {
                if self.check(&TokenKind::Or)
                    || (matches!(&self.peek().kind, TokenKind::Ident(s) if s == "or_else")
                        && self.peek_n(1).kind == TokenKind::LParen)
                {
                    let bad_span = self.peek().span;
                    return Err(PhosError::new(
                        self.file,
                        bad_span,
                        "`.or(...)` / `.or_else(...)` gibt es in Phos nicht mehr.",
                    )
                    .with_hint(
                        "Nutze stattdessen `|| wert` (lazy Ersatzwert) oder `|| match err:`.",
                    ));
                }
                let (field, fspan) = self.expect_ident("Feld- oder Methodenname")?;
                let span = expr.span().merge(fspan);
                expr = Expr::Field {
                    inferred_variant: false,
                    object: Box::new(expr),
                    field,
                    span,
                };
            } else if self.eat(&TokenKind::LParen) {
                // A literal context belongs only to a syntactically direct,
                // unqualified callee in a validated isolated header set.
                let wide_callee = if self.pos == primary_start + 2 && self.wide_locals.is_some() {
                    match &expr {
                        Expr::Ident(name, _) => self
                            .wide_call_signatures
                            .get(name)
                            .map(|signature| signature.parameters.clone()),
                        _ => None,
                    }
                } else {
                    None
                };
                let mut args = Vec::new();
                while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                    if let TokenKind::Ident(_) = &self.peek().kind
                        && self.peek_n(1).kind == TokenKind::Eq
                    {
                        let (aname, aspan) = self.expect_ident("Argumentname")?;
                        self.bump();
                        let val = self.parse_expr()?;
                        let span = aspan.merge(val.span());
                        args.push(CallArg {
                            name: Some(aname),
                            value: val,
                            span,
                        });
                    } else {
                        let val = if let Some(kind) = wide_callee
                            .as_ref()
                            .and_then(|params| params.get(args.len()))
                            .copied()
                            && let Some(literal) = self.try_wide_call_literal(kind)?
                        {
                            literal
                        } else {
                            self.parse_expr()?
                        };
                        let span = val.span();
                        args.push(CallArg {
                            name: None,
                            value: val,
                            span,
                        });
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let end = self.expect(&TokenKind::RParen, "`)`")?.span;
                let span = expr.span().merge(end);
                expr = Expr::Call {
                    callee: Box::new(expr),
                    args,
                    span,
                };
            } else if self.eat(&TokenKind::LBracket) {
                let index = self.parse_expr()?;
                let end = self.expect(&TokenKind::RBracket, "`]`")?.span;
                let span = expr.span().merge(end);
                expr = Expr::Index {
                    object: Box::new(expr),
                    index: Box::new(index),
                    span,
                };
            } else if self.check(&TokenKind::Question) {
                let qspan = self.bump().span;
                let span = expr.span().merge(qspan);
                expr = Expr::Try {
                    expr: Box::new(expr),
                    span,
                };
            } else if self.check(&TokenKind::Bang) {
                let (attach, aspan) = self.try_parse_attach()?.unwrap();
                let span = expr.span().merge(aspan);
                expr = Expr::Attach {
                    expr: Box::new(expr),
                    kind: attach,
                    span,
                };
            } else {
                break;
            }
        }
        if matches!(self.peek().kind, TokenKind::Ident(_))
            && !matches!(self.peek_n(1).kind, TokenKind::LParen)
        {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "Erwartet: Ausdrucksende. Einheiten-Suffix nur an Zahlenliteralen erlaubt.",
            ));
        }
        Ok(expr)
    }

    pub(super) fn parse_primary(&mut self) -> Result<Expr, PhosError> {
        // Check for foreign handshake block: `c(...) [-> Type] { ... }` or `rs(...) [-> Type] { ... }`
        if let TokenKind::Ident(ref name) = self.peek().kind
            && (name == "c" || name == "rs")
            && self.peek_n(1).kind == TokenKind::LParen
        {
            let saved = self.pos;
            if let Some(fb) = self.try_parse_foreign_block()? {
                return Ok(fb);
            }
            self.pos = saved;
        }

        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::LBrace => {
                self.bump();
                let mut pairs = Vec::new();
                while !self.check(&TokenKind::RBrace) {
                    let k = self.parse_expr()?;
                    self.expect(&TokenKind::Colon, "`:` im Map-Literal")?;
                    pairs.push((k, self.parse_expr()?));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let end = self.expect(&TokenKind::RBrace, "`}`")?.span;
                Ok(Expr::Map(pairs, tok.span.merge(end)))
            }
            TokenKind::Format(s, shortened) => {
                self.bump();
                let mut parts = Vec::new();
                let mut rest = s.as_str();
                while let Some((prefix, tail)) = rest.split_once('{') {
                    parts.push(Expr::Str(prefix.into(), tok.span));
                    let (src, next) = tail.split_once('}').ok_or_else(|| {
                        PhosError::new(self.file, tok.span, "Fehlendes } im F-String")
                    })?;
                    // Map the nested lexer's 1-based byte columns back onto
                    // the original f-string, including prior decoded escapes.
                    let start = s.len() - tail.len() + src.len() - src.trim_start().len();
                    let column = |col: usize| {
                        let decoded = start + col - 1;
                        tok.span.col_start
                            + 2
                            + decoded
                            + shortened.partition_point(|&i| i < decoded)
                    };
                    let mut tokens = crate::lexer::lex(src.trim(), self.file)?;
                    for t in &mut tokens {
                        t.span = Span::new(
                            tok.span.line,
                            column(t.span.col_start),
                            column(t.span.col_end),
                        );
                    }
                    let mut parser = Parser::new(tokens, self.file);
                    parser.in_test = self.in_test;
                    parts.push(parser.parse_expr()?);
                    parser.expect(&TokenKind::Newline, "Ende der Interpolation")?;
                    rest = next;
                }
                parts.push(Expr::Str(rest.into(), tok.span));
                Ok(Expr::Format(parts, tok.span))
            }
            TokenKind::WideDecimal(_) => Err(PhosError::new(
                self.file,
                tok.span,
                "Ungültige Ganzzahl oberhalb U128: benötigt eine explizite lokale Literalbindung I256/U256 bis I4096/U4096.",
            )),
            TokenKind::Int(v) => {
                self.bump();
                self.number(v.to_string(), tok.span)
            }
            TokenKind::Float(v) => {
                self.bump();
                self.number(v, tok.span)
            }
            TokenKind::Embed(asset) => {
                self.bump();
                Ok(Expr::Embed(asset, tok.span))
            }
            TokenKind::Str(s) => {
                self.bump();
                Ok(Expr::Str(s, tok.span))
            }
            TokenKind::True => {
                self.bump();
                Ok(Expr::Bool(true, tok.span))
            }
            TokenKind::False => {
                self.bump();
                Ok(Expr::Bool(false, tok.span))
            }
            TokenKind::SelfKw => {
                self.bump();
                Ok(Expr::Ident("self".to_string(), tok.span))
            }
            TokenKind::Ident(name) => {
                self.bump();
                let name = if self.in_test && name == "stdout" && self.check(&TokenKind::LParen) {
                    "#stdout".into()
                } else {
                    name
                };
                Ok(Expr::Ident(name, tok.span))
            }
            TokenKind::LParen => {
                self.bump();
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "`)`")?;
                Ok(inner)
            }
            TokenKind::LBracket => {
                let start = self.bump().span;
                let mut items = Vec::new();
                while !self.check(&TokenKind::RBracket) && !self.check(&TokenKind::Eof) {
                    items.push(self.parse_expr()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let end = self.expect(&TokenKind::RBracket, "`]`")?.span;
                Ok(Expr::List(items, start.merge(end)))
            }
            _ => Err(PhosError::new(
                self.file,
                tok.span,
                format!("Unerwartetes Token im Ausdruck: {:?}.", tok.kind),
            )),
        }
    }
}
