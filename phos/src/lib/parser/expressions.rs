use super::*;

impl Parser<'_> {
    /// Parses an expression allowed at statement/assignment/return top level (may end with `|| wert` or `|| match err:`).
    pub(super) fn parse_stmt_expr(&mut self) -> Result<Expr, PhosError> {
        let left = self.parse_expr_base()?;
        if self.check(&TokenKind::PipePipe) {
            self.parse_or_else_tail(left)
        } else if self.eat(&TokenKind::Colon) {
            Ok(Expr::Object {
                span: left.span(),
                head: Box::new(left),
                body: self.parse_object_body()?,
            })
        } else {
            Ok(left)
        }
    }

    /// Parses a general expression (inside operators, calls, conditions, parens) where `||` is forbidden.
    pub(super) fn parse_expr(&mut self) -> Result<Expr, PhosError> {
        let expr = self.parse_expr_base()?;
        if self.check(&TokenKind::PipePipe) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "`||` darf nicht mitten in Ausdrücken stehen.",
            )
            .with_hint(
                "`||` ist nur direkt an Zuweisungen (`wert := ... || ...`), `return` oder als eigene Zeile erlaubt.",
            ));
        }
        Ok(expr)
    }

    pub(super) fn parse_expr_base(&mut self) -> Result<Expr, PhosError> {
        if self.check(&TokenKind::Match) {
            let (scrutinee, arms, span) = self.parse_match_parts(true)?;
            return Ok(Expr::Match {
                scrutinee: scrutinee.map(Box::new),
                arms,
                span,
            });
        }
        if self.check(&TokenKind::If) {
            return self.parse_if_expr();
        }
        self.parse_or()
    }

    pub(super) fn parse_or_else_tail(&mut self, mut left: Expr) -> Result<Expr, PhosError> {
        while self.check(&TokenKind::PipePipe) {
            let pp_span = self.peek().span;
            if matches!(
                left,
                Expr::Binary { .. }
                    | Expr::Unary { .. }
                    | Expr::Range { .. }
                    | Expr::Match { .. }
                    | Expr::If { .. }
            ) {
                return Err(PhosError::new(
                    self.file,
                    pp_span,
                    "`||` darf nicht mitten in zusammengesetzten Ausdrücken stehen (z. B. `a + expr || 0`).",
                )
                .with_hint(
                    "Binde den fehlbaren Ausdruck zuerst auf einer eigenen Zeile: `val := expr || 0`.",
                ));
            }
            self.bump(); // consume `||`
            if self.check(&TokenKind::Match) {
                let mspan = self.bump().span;
                if self.check(&TokenKind::Colon) {
                    return Err(PhosError::new(
                        self.file,
                        mspan.merge(self.peek().span),
                        "`|| match:` benötigt einen Fehlernamen (z. B. `|| match err:`).",
                    )
                    .with_hint(
                        "`match:` ohne Namen ist für Bedingungen reserviert; benenne den Fehler explizit.",
                    ));
                }
                let (err_name, _) = self.expect_ident("Fehlername nach `|| match`")?;
                self.expect(&TokenKind::Colon, "`:` nach Fehlername in `|| match`")?;
                self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")?;
                self.expect(
                    &TokenKind::Indent,
                    "eingerückte `match`-Arme nach `|| match`",
                )?;
                let (arms, end) = self.parse_match_arms(true, false)?;
                let span = left.span().merge(end);
                return Ok(Expr::OrMatch {
                    expr: Box::new(left),
                    err_name,
                    arms,
                    span,
                });
            }
            let fallback = self.parse_expr_base()?;
            let span = left.span().merge(fallback.span());
            left = Expr::OrElse {
                expr: Box::new(left),
                fallback: Box::new(fallback),
                span,
            };
        }
        Ok(left)
    }
}
