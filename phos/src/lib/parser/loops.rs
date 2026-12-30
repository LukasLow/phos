use super::*;

impl Parser<'_> {
    pub(super) fn parse_while(&mut self) -> Result<Stmt, PhosError> {
        let start = self.expect(&TokenKind::While, "`while`")?.span;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "`:` nach `while`-Bedingung")?;
        let body = self.parse_block()?;
        Ok(Stmt::While {
            cond,
            body,
            span: start,
        })
    }

    pub(super) fn parse_for(&mut self) -> Result<Stmt, PhosError> {
        let start = self.expect(&TokenKind::For, "`for`")?.span;
        let (var, var_span) = self.expect_ident("Schleifenvariable")?;
        let second = if self.eat(&TokenKind::Comma) {
            Some(self.expect_ident("zweite Schleifenvariable")?.0)
        } else {
            None
        };
        self.expect(&TokenKind::In, "`in`")?;
        let iter = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "`:` nach `for`-Kopf")?;
        let body = self.parse_block()?;
        Ok(Stmt::For {
            second,
            var,
            var_span,
            iter,
            body,
            span: start,
        })
    }
}
