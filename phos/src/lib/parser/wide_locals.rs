//! Explicit local fixed wide decimal values and read-only aliases only.
use super::*;
use std::collections::HashSet;

impl Parser<'_> {
    pub(super) fn parse_wide_binding(&mut self, kind: WideIntKind) -> Result<Stmt, PhosError> {
        if self.wide_locals.is_none() {
            return Err(self.wide_error(self.peek().span));
        }
        let (name, name_span) = self.expect_ident("Variablenname")?;
        let ty = kind.ty(self.bump().span);
        self.expect(
            &TokenKind::ColonEq,
            "`:=` für lokale breite Ganzzahl-Literalbindung",
        )?;
        let start = self.peek().span;
        let negative = self.eat(&TokenKind::Minus);
        let token = self.bump();
        let digits = match token.kind {
            TokenKind::Int(value) => value.to_string(),
            TokenKind::WideDecimal(value) => value,
            _ => return Err(self.wide_error(token.span)),
        };
        if !matches!(
            self.peek().kind,
            TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof
        ) {
            return Err(self.wide_error(self.peek().span));
        }
        let span = start.merge(token.span);
        let decimal = kind.literal(&digits, negative).ok_or_else(|| {
            PhosError::new(
                self.file,
                span,
                format!("Ganzzahl außerhalb des {}-Bereichs.", kind.name()),
            )
        })?;
        *self.wide_locals.as_mut().expect("enabled above") += 1;
        self.eat(&TokenKind::Newline);
        Ok(Stmt::Bind {
            name,
            name_span,
            ty: Some(ty),
            value: Expr::WideInt(kind, decimal, span),
            span: name_span.merge(span),
        })
    }
    fn wide_error(&self, span: Span) -> PhosError {
        PhosError::new(
            self.file,
            span,
            "I256/U256 bis I4096/U4096 unterstützen zunächst nur direkte Dezimalliterale in flachen lokalen Bindungen und lokale !read-Aliase und direkte Ausgabe in gewöhnlichen freien parameterlosen Funktionen.",
        )
    }
    pub(super) fn validate_wide_body(
        &self,
        body: &[Stmt],
        expected: usize,
        function_span: Span,
    ) -> Result<(), PhosError> {
        let mut wide = HashSet::new();
        let mut scalar = HashSet::new();
        let mut count = 0;
        for statement in body {
            match statement {
                Stmt::Bind {
                    name,
                    name_span,
                    ty,
                    value: Expr::WideInt(kind, _, _),
                    ..
                } => {
                    if name == "print"
                        || !crate::checker::is_lower_name(name)
                        || scalar.contains(name)
                        || !wide.insert(name.clone())
                        || !matches!(ty, Some(TypeExpr::Named {path, args, ..}) if path == &[kind.name()] && args.is_empty())
                    {
                        return Err(self.wide_error(*name_span));
                    }
                    count += 1;
                }
                Stmt::Bind {
                    name,
                    name_span,
                    ty: None,
                    value:
                        Expr::Attach {
                            expr,
                            kind: AttachKind::Read,
                            ..
                        },
                    ..
                } if matches!(expr.as_ref(), Expr::Ident(source, _) if wide.contains(source)) => {
                    if name == "print"
                        || !crate::checker::is_lower_name(name)
                        || scalar.contains(name)
                        || !wide.insert(name.clone())
                    {
                        return Err(self.wide_error(*name_span));
                    }
                }
                Stmt::Bind {
                    name,
                    name_span,
                    ty,
                    value,
                    ..
                } => {
                    if name == "print" || wide.contains(name) || scalar.contains(name) || !scalar_expr(value, &scalar)
                        || !ty.as_ref().is_none_or(|t| matches!(t, TypeExpr::Named {path, args, ..} if path.len() == 1 && args.is_empty() && (crate::types_check::is_builtin_copy_type_name(&path[0]) || path[0] == "Str"))) {
                        return Err(self.wide_error(*name_span));
                    }
                    scalar.insert(name.clone());
                }
                Stmt::Expr {
                    expr: Expr::Call { callee, args, .. },
                    ..
                } if matches!(callee.as_ref(), Expr::Ident(n, _) if n == "print") => {
                    for arg in args {
                        if arg.name.is_some()
                            || !(matches!(&arg.value, Expr::Ident(name, _) if wide.contains(name))
                                || matches!(&arg.value, Expr::Attach { expr, kind: AttachKind::Read, .. } if matches!(expr.as_ref(), Expr::Ident(name, _) if wide.contains(name)))
                                || scalar_expr(&arg.value, &scalar))
                        {
                            return Err(self.wide_error(arg.span));
                        }
                    }
                }
                _ => return Err(self.wide_error(statement_span(statement))),
            }
        }
        if count != expected {
            return Err(self.wide_error(function_span));
        }
        Ok(())
    }
}
fn statement_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::With { span, .. }
        | Stmt::ComptimeIf { span, .. }
        | Stmt::Extern { span, .. }
        | Stmt::Bind { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::CompoundAssign { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span }
        | Stmt::If { span, .. }
        | Stmt::While { span, .. }
        | Stmt::For { span, .. }
        | Stmt::Match { span, .. }
        | Stmt::Start { span, .. }
        | Stmt::Wait { span, .. }
        | Stmt::Drop { span, .. }
        | Stmt::Expr { span, .. } => *span,
    }
}
fn scalar_expr(expr: &Expr, locals: &HashSet<String>) -> bool {
    match expr {
        Expr::Int(..) | Expr::Float(..) | Expr::Bool(..) | Expr::Str(..) => true,
        Expr::Ident(name, _) => locals.contains(name),
        Expr::Unary { expr, .. } => scalar_expr(expr, locals),
        Expr::Binary { left, right, .. } => scalar_expr(left, locals) && scalar_expr(right, locals),
        _ => false,
    }
}
