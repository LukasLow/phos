use super::*;

impl Parser<'_> {
    pub(super) fn parse_match_stmt(&mut self) -> Result<Stmt, PhosError> {
        let (scrutinee, arms, span) = self.parse_match_parts(false)?;
        Ok(Stmt::Match {
            scrutinee,
            arms,
            span,
        })
    }

    pub(super) fn parse_match_parts(
        &mut self,
        is_expr: bool,
    ) -> Result<(Option<Expr>, Vec<MatchArm>, Span), PhosError> {
        let start = self.expect(&TokenKind::Match, "`match`")?.span;
        let scrutinee = if self.check(&TokenKind::Colon) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::Colon, "`:` nach `match`-Ausdruck")?;
        self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")?;
        self.expect(&TokenKind::Indent, "eingerückte `match`-Arme")?;

        let (arms, end) = self.parse_match_arms(scrutinee.is_some(), is_expr)?;
        Ok((scrutinee, arms, start.merge(end)))
    }

    pub(super) fn parse_match_arms(
        &mut self,
        has_scrutinee: bool,
        is_expr: bool,
    ) -> Result<(Vec<MatchArm>, Span), PhosError> {
        let mut arms = Vec::new();
        self.skip_newlines();
        while !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
            let pattern =
                if has_scrutinee || matches!(&self.peek().kind,TokenKind::Ident(s) if s=="_") {
                    self.parse_pattern()?
                } else {
                    Pattern::Condition(self.parse_expr()?)
                };
            let pspan = pattern.span();
            self.expect(&TokenKind::Colon, "`:` nach `match`-Muster")?;
            let body = if self.check(&TokenKind::Newline) {
                let block = self.parse_block()?;
                MatchBody::Block(if is_expr {
                    self.promote_match_value_block(block)
                } else {
                    block
                })
            } else if is_expr && self.check(&TokenKind::If) {
                MatchBody::Expr(self.parse_if_expr()?)
            } else if matches!(
                self.peek().kind,
                TokenKind::Return | TokenKind::Fail | TokenKind::Break | TokenKind::Continue
            ) {
                let stmt = self.parse_stmt()?;
                MatchBody::Block(vec![stmt])
            } else {
                match self.parse_stmt()? {
                    Stmt::Expr { expr, .. } => MatchBody::Expr(expr),
                    stmt => MatchBody::Block(vec![stmt]),
                }
            };
            arms.push(MatchArm {
                pattern,
                body,
                span: pspan,
            });
            self.skip_newlines();
        }
        let end = self.expect(&TokenKind::Dedent, "Block-Ende")?.span;
        Ok((arms, end))
    }

    pub(super) fn parse_pattern(&mut self) -> Result<Pattern, PhosError> {
        match &self.peek().kind {
            TokenKind::Int(v) => {
                let v = *v;
                let span = self.bump().span;
                Ok(Pattern::Int(v, span))
            }
            TokenKind::Str(s) => {
                let s = s.clone();
                let span = self.bump().span;
                Ok(Pattern::Str(s, span))
            }
            TokenKind::Ident(name) => {
                let first = name.clone();
                let start = self.bump().span;
                if first == "_" {
                    return Ok(Pattern::Wildcard(start));
                }
                let (mut path, mut end, dotted_prefix) = self.qualified_path(first, start, true)?;
                if self.eat(&TokenKind::LParen) {
                    let mut bindings = Vec::new();
                    while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                        bindings.push(self.parse_pattern()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    end = self.expect(&TokenKind::RParen, "`)`")?.span;
                    Ok(Pattern::Variant {
                        path,
                        dotted_prefix,
                        bindings,
                        span: start.merge(end),
                    })
                } else if path.len() > 1 || path[0].chars().next().is_some_and(|c| c.is_uppercase())
                {
                    Ok(Pattern::Variant {
                        path,
                        dotted_prefix,
                        bindings: Vec::new(),
                        span: start.merge(end),
                    })
                } else {
                    Ok(Pattern::Ident(path.remove(0), start))
                }
            }
            _ => Err(PhosError::new(
                self.file,
                self.peek().span,
                format!("Ungültiges `match`-Muster: {:?}.", self.peek().kind),
            )),
        }
    }
}
