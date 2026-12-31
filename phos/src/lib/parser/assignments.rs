use super::*;

impl Parser<'_> {
    pub(super) fn parse_simple_stmt(&mut self) -> Result<Stmt, PhosError> {
        // Recognize a wide type only in a direct, unqualified annotation.
        // Wide type spellings can still be ordinary GROSS value names elsewhere.
        if matches!(&self.peek().kind, TokenKind::Ident(_))
            && let TokenKind::Ident(name) = &self.peek_n(1).kind
            && !matches!(&self.peek_n(2).kind, TokenKind::Colon | TokenKind::Dot)
        {
            if let Some(kind) = WideIntKind::from_name(name) {
                if self.peek_n(2).kind != TokenKind::ColonEq {
                    return Err(PhosError::new(
                        self.file,
                        self.peek_n(1).span,
                        "I256/U256 bis I4096/U4096 sind nur als explizite lokale Literalbindung mit `:=` verfügbar.",
                    ));
                }
                return self.parse_wide_binding(kind);
            }
            if WideIntKind::is_lowercase_name(name)
                && matches!(&self.peek_n(2).kind, TokenKind::ColonEq | TokenKind::Eq)
            {
                return Err(PhosError::new(
                    self.file,
                    self.peek_n(1).span,
                    "Verwende einen expliziten lokalen Typ von I256/U256 bis I4096/U4096 mit einem Dezimalliteral.",
                ));
            }
        }
        if let TokenKind::Ident(name) = self.peek().kind.clone()
            && self.peek_n(1).kind == TokenKind::Bang
            && self.peek_n(2).kind == TokenKind::Ident("with".into())
        {
            let span = self.bump().span;
            self.bump();
            self.bump();
            self.expect(&TokenKind::Colon, "`:` nach !with")?;
            return Ok(Stmt::With {
                name,
                body: self.parse_object_body()?,
                span,
            });
        }
        if let TokenKind::Ident(_) = &self.peek().kind
            && matches!(self.peek_n(1).kind, TokenKind::Ident(_) | TokenKind::Fn)
        {
            let saved = self.pos;
            let saved_dots = self.dotted_paths.len();
            if let Ok((name, nspan)) = self.expect_ident("Variablenname")
                && let Ok(ty) = self.parse_type()
            {
                if self.eat(&TokenKind::ColonEq) {
                    let value = self.parse_stmt_expr()?;
                    let end = value.span();
                    let _ = self.eat(&TokenKind::Newline);
                    return Ok(Stmt::Bind {
                        name,
                        name_span: nspan,
                        ty: Some(ty),
                        value,
                        span: nspan.merge(end),
                    });
                } else if self.eat(&TokenKind::Eq) {
                    let value = self.parse_stmt_expr()?;
                    let end = value.span();
                    let _ = self.eat(&TokenKind::Newline);
                    return Ok(Stmt::Assign {
                        target: Expr::Ident(name, nspan),
                        ty: Some(ty),
                        value,
                        span: nspan.merge(end),
                    });
                }
            }
            self.pos = saved;
            self.dotted_paths.truncate(saved_dots);
        }

        let lhs = self.parse_expr_base()?;
        let start = lhs.span();

        if self.eat(&TokenKind::ColonEq) {
            let (name, name_span) = match lhs {
                Expr::Ident(n, sp) => (n, sp),
                _ => {
                    return Err(PhosError::new(
                        self.file,
                        start,
                        "Links von `:=` muss ein einfacher Variablenname stehen.",
                    ));
                }
            };
            let value = self.parse_stmt_expr()?;
            let end = value.span();
            let _ = self.eat(&TokenKind::Newline);
            return Ok(Stmt::Bind {
                name,
                name_span,
                ty: None,
                value,
                span: start.merge(end),
            });
        }

        if self.eat(&TokenKind::Eq) {
            let value = self.parse_stmt_expr()?;
            let end = value.span();
            let _ = self.eat(&TokenKind::Newline);
            return Ok(Stmt::Assign {
                target: lhs,
                ty: None,
                value,
                span: start.merge(end),
            });
        }

        let compound = match &self.peek().kind {
            TokenKind::PlusEq => Some(CompoundOp::Add),
            TokenKind::MinusEq => Some(CompoundOp::Sub),
            TokenKind::StarEq => Some(CompoundOp::Mul),
            TokenKind::SlashEq => Some(CompoundOp::Div),
            _ => None,
        };
        if let Some(op) = compound {
            self.bump();
            let value = self.parse_expr()?;
            let end = value.span();
            let _ = self.eat(&TokenKind::Newline);
            return Ok(Stmt::CompoundAssign {
                target: lhs,
                op,
                value,
                span: start.merge(end),
            });
        }

        let expr = if self.check(&TokenKind::PipePipe) {
            self.parse_or_else_tail(lhs)?
        } else {
            lhs
        };
        let _ = self.eat(&TokenKind::Newline);
        if let Expr::Attach {
            expr,
            kind: AttachKind::Drop,
            span,
        } = expr
        {
            return Ok(Stmt::Drop { expr: *expr, span });
        }
        Ok(Stmt::Expr {
            span: expr.span(),
            expr,
        })
    }
}
