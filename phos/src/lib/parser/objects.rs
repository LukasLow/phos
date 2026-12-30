use super::*;

impl Parser<'_> {
    // Only a value position can start construction. Colons in if/while headers
    // and in module paths keep their ordinary meaning.
    pub(super) fn parse_value(&mut self) -> Result<Expr, PhosError> {
        let head = self.parse_expr()?;
        if !self.eat(&TokenKind::Colon) {
            return Ok(head);
        }
        Ok(Expr::Object {
            span: head.span(),
            head: Box::new(head),
            body: self.parse_object_body()?,
        })
    }

    pub(super) fn parse_object_body(&mut self) -> Result<Vec<Stmt>, PhosError> {
        self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")?;
        self.expect(&TokenKind::Indent, "eingerückter Objektblock")?;
        let mut body = Vec::new();
        while !self.eat(&TokenKind::Dedent) {
            body.push(self.parse_object_entry()?);
        }
        Ok(body)
    }

    pub(super) fn parse_object_entry(&mut self) -> Result<Stmt, PhosError> {
        let span = self.peek().span;
        if self.eat(&TokenKind::If) {
            let cond = self.parse_expr()?;
            self.expect(&TokenKind::Colon, "`:` nach Bedingung")?;
            let body = self.parse_object_body()?;
            let mut branches = vec![(cond, body)];
            while self.eat(&TokenKind::ElseIf) {
                let econd = self.parse_expr()?;
                self.expect(&TokenKind::Colon, "`:` nach Bedingung")?;
                let ebody = self.parse_object_body()?;
                branches.push((econd, ebody));
            }
            let has_else = self.eat(&TokenKind::Else);
            if has_else && self.check(&TokenKind::If) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Verwende `match:` für mehrere Bedingungen im Objektblock.",
                ));
            }
            let else_body = if has_else {
                self.expect(&TokenKind::Colon, "`:` nach else")?;
                Some(self.parse_object_body()?)
            } else {
                None
            };
            return Ok(Stmt::If {
                branches,
                else_body,
                span,
            });
        }
        // A flat guard match has exactly the control flow of ordered if branches.
        if self.eat(&TokenKind::Match) {
            self.expect(&TokenKind::Colon, "`match:`")?;
            self.expect(&TokenKind::Newline, "Zeilenumbruch")?;
            self.expect(&TokenKind::Indent, "eingerückte Bedingungen")?;
            let mut branches = Vec::new();
            let mut else_body = None;
            while !self.eat(&TokenKind::Dedent) {
                if else_body.is_some() {
                    return Err(PhosError::new(
                        self.file,
                        self.peek().span,
                        "`_` muss der letzte match-Zweig sein.",
                    ));
                }
                let cond = self.parse_expr()?;
                self.expect(&TokenKind::Colon, "`:` nach Bedingung")?;
                let body = if self.check(&TokenKind::Newline) {
                    self.parse_object_body()?
                } else {
                    vec![self.parse_object_entry()?]
                };
                if matches!(&cond,Expr::Ident(n,_) if n=="_") {
                    else_body = Some(body);
                } else {
                    branches.push((cond, body));
                }
            }
            return Ok(Stmt::If {
                branches,
                else_body,
                span,
            });
        }
        let expr = self.parse_value()?;
        if self.eat(&TokenKind::Eq) {
            let value = self.parse_value()?;
            self.eat(&TokenKind::Newline);
            return Ok(Stmt::Assign {
                target: expr,
                ty: None,
                value,
                span,
            });
        }
        self.eat(&TokenKind::Newline);
        Ok(Stmt::Expr { expr, span })
    }
}
