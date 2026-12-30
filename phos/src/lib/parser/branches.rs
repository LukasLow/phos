use super::*;

impl Parser<'_> {
    pub(super) fn parse_comptime_if_stmt(&mut self) -> Result<Stmt, PhosError> {
        let start = self.expect(&TokenKind::Comptime, "`comptime`")?.span;
        self.expect(&TokenKind::If, "`if` nach `comptime`")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "`:` nach `comptime if`-Bedingung")?;
        let body = self.parse_block()?;
        let mut branches = vec![(cond, body)];
        self.skip_newlines();
        while self.eat(&TokenKind::ElseIf) {
            let econd = self.parse_expr()?;
            self.expect(&TokenKind::Colon, "`:` nach `elseif`-Bedingung")?;
            let ebody = self.parse_block()?;
            branches.push((econd, ebody));
            self.skip_newlines();
        }
        let else_body = if self.eat(&TokenKind::Else) {
            if self.check(&TokenKind::If) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Phos nutzt `elseif` statt `else if`.",
                )
                .with_hint("Schreibe `elseif <Bedingung>:` statt `else if <Bedingung>:`."));
            }
            self.expect(&TokenKind::Colon, "else:")?;
            Some(self.parse_block()?)
        } else {
            None
        };
        Ok(Stmt::ComptimeIf {
            branches,
            else_body,
            span: start,
        })
    }

    pub(super) fn parse_if_cond(&mut self, kw: &str) -> Result<Expr, PhosError> {
        let cond = self.parse_expr()?;
        if self.check(&TokenKind::ColonEq) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                format!("Bindungen mit `:=` innerhalb von `{kw}` gibt es in Phos nicht."),
            ));
        }
        Ok(cond)
    }

    pub(super) fn parse_if_parts(&mut self) -> Result<IfParts, PhosError> {
        let start = self.expect(&TokenKind::If, "`if`")?.span;
        let cond = self.parse_if_cond("if")?;
        self.expect(&TokenKind::Colon, "`:` nach `if`-Bedingung")?;
        let body = self.parse_block()?;
        let mut branches = vec![(cond, body)];
        self.skip_newlines();
        while self.eat(&TokenKind::ElseIf) {
            let econd = self.parse_if_cond("elseif")?;
            self.expect(&TokenKind::Colon, "`:` nach `elseif`-Bedingung")?;
            let ebody = self.parse_block()?;
            branches.push((econd, ebody));
            self.skip_newlines();
        }
        let else_body = if self.eat(&TokenKind::Else) {
            if self.check(&TokenKind::If) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Phos nutzt `elseif` statt `else if`.",
                )
                .with_hint("Schreibe `elseif <Bedingung>:` statt `else if <Bedingung>:`."));
            }
            self.expect(&TokenKind::Colon, "`:` nach else")?;
            Some(self.parse_block()?)
        } else {
            None
        };
        let end = self.tokens[self.pos.saturating_sub(1)].span;
        Ok(IfParts {
            branches,
            else_body,
            span: start.merge(end),
        })
    }

    pub(super) fn parse_if(&mut self) -> Result<Stmt, PhosError> {
        let IfParts {
            branches,
            else_body,
            span,
        } = self.parse_if_parts()?;
        Ok(Stmt::If {
            branches,
            else_body,
            span,
        })
    }

    pub(super) fn parse_if_expr(&mut self) -> Result<Expr, PhosError> {
        let IfParts {
            branches: raw_branches,
            else_body: raw_else,
            span,
        } = self.parse_if_parts()?;
        let Some(else_stmts) = raw_else else {
            return Err(PhosError::new(
                self.file,
                span,
                "Ein `if`-Ausdruck im Wertkontext benötigt einen `else:`-Zweig.",
            )
            .with_hint("Ergänze einen `else:`-Zweig, damit jeder Weg einen Wert liefert."));
        };
        let mut branches = Vec::with_capacity(raw_branches.len());
        for (cond, body) in raw_branches {
            branches.push((cond, self.promote_if_value_block(body, span)?));
        }
        let else_body = self.promote_if_value_block(else_stmts, span)?;
        Ok(Expr::If {
            branches,
            else_body,
            span,
        })
    }

    pub(super) fn promote_if_value_block(
        &self,
        mut stmts: Vec<Stmt>,
        fallback_span: Span,
    ) -> Result<Vec<Stmt>, PhosError> {
        let Some(last) = stmts.pop() else {
            return Err(PhosError::new(
                self.file,
                fallback_span,
                "Jeder Zweig eines `if`-Ausdrucks muss einen Wert liefern.",
            ));
        };
        let promoted = match last {
            Stmt::Expr { .. }
            | Stmt::Return { .. }
            | Stmt::Break { .. }
            | Stmt::Continue { .. } => last,
            Stmt::If {
                branches,
                else_body: Some(eb),
                span,
            } => {
                let mut promoted_branches = Vec::with_capacity(branches.len());
                for (cond, body) in branches {
                    promoted_branches.push((cond, self.promote_if_value_block(body, span)?));
                }
                let promoted_else = self.promote_if_value_block(eb, span)?;
                Stmt::Expr {
                    expr: Expr::If {
                        branches: promoted_branches,
                        else_body: promoted_else,
                        span,
                    },
                    span,
                }
            }
            Stmt::If {
                else_body: None,
                span,
                ..
            } => {
                return Err(PhosError::new(
                    self.file,
                    span,
                    "Ein `if`-Ausdruck im Wertkontext benötigt einen `else:`-Zweig.",
                )
                .with_hint("Ergänze einen `else:`-Zweig, damit jeder Weg einen Wert liefert."));
            }
            Stmt::Match {
                scrutinee,
                mut arms,
                span,
            } => {
                for arm in &mut arms {
                    if let MatchBody::Block(block) = &mut arm.body {
                        let taken = std::mem::take(block);
                        *block = self.promote_match_value_block(taken);
                    }
                }
                Stmt::Expr {
                    expr: Expr::Match {
                        scrutinee: scrutinee.map(Box::new),
                        arms,
                        span,
                    },
                    span,
                }
            }
            Stmt::ComptimeIf {
                branches,
                else_body,
                span,
            } => {
                let mut promoted_branches = Vec::with_capacity(branches.len());
                for (cond, body) in branches {
                    promoted_branches.push((cond, self.promote_if_value_block(body, span)?));
                }
                let promoted_else = match else_body {
                    Some(eb) => Some(self.promote_if_value_block(eb, span)?),
                    None => None,
                };
                Stmt::ComptimeIf {
                    branches: promoted_branches,
                    else_body: promoted_else,
                    span,
                }
            }
            other => {
                let sp = match &other {
                    Stmt::Bind { span, .. }
                    | Stmt::Assign { span, .. }
                    | Stmt::CompoundAssign { span, .. }
                    | Stmt::While { span, .. }
                    | Stmt::For { span, .. }
                    | Stmt::Start { span, .. }
                    | Stmt::Wait { span, .. }
                    | Stmt::Drop { span, .. }
                    | Stmt::With { span, .. }
                    | Stmt::Extern { span, .. } => *span,
                    _ => fallback_span,
                };
                return Err(PhosError::new(
                    self.file,
                    sp,
                    "Jeder Zweig eines `if`-Ausdrucks muss einen Wert liefern oder den Block verlassen.",
                ));
            }
        };
        stmts.push(promoted);
        Ok(stmts)
    }

    pub(super) fn promote_match_value_block(&self, mut stmts: Vec<Stmt>) -> Vec<Stmt> {
        let Some(last) = stmts.pop() else {
            return stmts;
        };
        let promoted = match last {
            Stmt::If {
                branches,
                else_body: Some(eb),
                span,
            } => {
                let mut promoted_branches = Vec::with_capacity(branches.len());
                let mut ok = true;
                for (cond, body) in branches {
                    match self.promote_if_value_block(body.clone(), span) {
                        Ok(b) => promoted_branches.push((cond, b)),
                        Err(_) => {
                            ok = false;
                            promoted_branches.push((cond, body));
                        }
                    }
                }
                if ok && let Ok(promoted_else) = self.promote_if_value_block(eb.clone(), span) {
                    Stmt::Expr {
                        expr: Expr::If {
                            branches: promoted_branches,
                            else_body: promoted_else,
                            span,
                        },
                        span,
                    }
                } else {
                    Stmt::If {
                        branches: promoted_branches,
                        else_body: Some(eb),
                        span,
                    }
                }
            }
            Stmt::Match {
                scrutinee,
                mut arms,
                span,
            } => {
                for arm in &mut arms {
                    if let MatchBody::Block(block) = &mut arm.body {
                        let taken = std::mem::take(block);
                        *block = self.promote_match_value_block(taken);
                    }
                }
                Stmt::Expr {
                    expr: Expr::Match {
                        scrutinee: scrutinee.map(Box::new),
                        arms,
                        span,
                    },
                    span,
                }
            }
            other => other,
        };
        stmts.push(promoted);
        stmts
    }
}
