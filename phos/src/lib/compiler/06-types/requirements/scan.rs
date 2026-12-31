use super::*;
fn named(text: &str, span: Span) -> TypeExpr {
    TypeExpr::Named {
        path: vec![text.to_owned()],
        args: vec![],
        span,
    }
}
fn ident(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Ident(n, _) => Some(n),
        Expr::Attach { expr, .. } => ident(expr),
        _ => None,
    }
}
impl Scan<'_> {
    fn hint(&self, e: &Expr) -> Option<TypeExpr> {
        let ty = match e {
            Expr::Str(..) | Expr::Format(..) => "Str",
            Expr::Int(..) => "Int",
            Expr::Bool(..) => "Bool",
            Expr::Float(..) => "F64",
            Expr::Ident(n, _) => {
                if let Some((_, ty)) = self.bindings.iter().rev().find(|(name, _)| name == n) {
                    return ty.clone();
                }
                return self.func.params.iter().find(|p| p.name == *n)?.ty.clone();
            }
            Expr::Index { object, index, .. } if matches!(index.as_ref(), Expr::Range { .. }) => {
                let TypeExpr::Named { path, args, .. } = self.hint(object)? else {
                    return None;
                };
                if path.len() != 1
                    || !matches!(path[0].as_str(), "List" | "Slice")
                    || args.len() != 1
                {
                    return None;
                }
                return Some(TypeExpr::Named {
                    path: vec!["Slice".into()],
                    args,
                    span: e.span(),
                });
            }
            Expr::Attach { expr, .. } => return self.hint(expr),
            _ => return None,
        };
        Some(named(ty, e.span()))
    }
    fn call(
        &mut self,
        callee: &Expr,
        args: &[CallArg],
        expected: Option<&TypeExpr>,
        display_result: bool,
    ) -> Result<(), PhosError> {
        let span = callee.span();
        if let Expr::Field { object, field, .. } = callee
            && let Some(&(slot, ty)) = ident(object).and_then(|n| self.slots.get(n))
        {
            if let Some(existing) = self
                .needs
                .iter()
                .find(|r| r.generic == ty && r.method == *field)
            {
                if existing.params.len() != args.len() {
                    return Err(PhosError::new(
                        self.file,
                        span,
                        format!("Falsche Anzahl Argumente für `{ty}.{field}`."),
                    ));
                }
                return Ok(());
            }
            let mut params = Vec::new();
            for arg in args {
                let Some(ty) = self.hint(&arg.value) else {
                    return Err(PhosError::new(
                        self.file,
                        arg.span,
                        "Argumenttyp nicht ableitbar. Gib eine Methodensignatur über einen Contract an.",
                    ));
                };
                let attach = match &arg.value {
                    Expr::Attach { kind, .. } => Some(*kind),
                    _ => None,
                };
                params.push(Param {
                    name: String::new(),
                    name_span: None,
                    is_self: false,
                    ty: Some(ty),
                    attach,
                    span: arg.span,
                });
            }
            let mutable = self.func.params.iter().any(|p| {
                Some(p.name.as_str()) == ident(object) && p.attach == Some(AttachKind::Mut)
            });
            return self.insert(
                Need {
                    slot,
                    generic: ty.into(),
                    operator: None,
                    display_result,
                    method: field.clone(),
                    mutable,
                    params,
                    result: expected.cloned(),
                    result_borrow: None,
                },
                span,
            );
        }
        let called = match callee {
            Expr::Ident(n, _) => self.local.get(n),
            Expr::ModuleAccess { module, member, .. } => self
                .imports
                .get(module)
                .and_then(|api| api.requirements.get(member)),
            _ => None,
        };
        for req in called.into_iter().flatten() {
            if let Some(&(slot, ty)) = args
                .get(req.slot)
                .and_then(|a| ident(&a.value))
                .and_then(|n| self.slots.get(n))
            {
                self.insert(
                    Need {
                        slot,
                        generic: ty.into(),
                        ..req.clone()
                    },
                    span,
                )?;
            }
        }
        Ok(())
    }
    fn arms(&mut self, arms: &[MatchArm], expected: Option<&TypeExpr>) -> Result<(), PhosError> {
        for arm in arms {
            if let Pattern::Condition(cond) = &arm.pattern {
                self.expr(cond, Some(&named("Bool", cond.span())))?;
            }
            match &arm.body {
                MatchBody::Expr(e) => self.expr(e, expected)?,
                MatchBody::Block(b) => self.block(b)?,
            }
        }
        Ok(())
    }
    fn operator(&mut self, operand: &Expr, op: Operator) -> Result<(), PhosError> {
        if let Some(&(slot, ty)) = ident(operand).and_then(|n| self.slots.get(n)) {
            self.insert(
                Need {
                    slot,
                    generic: ty.into(),
                    method: String::new(),
                    operator: Some(op),
                    display_result: false,
                    mutable: false,
                    params: vec![],
                    result: None,
                    result_borrow: None,
                },
                operand.span(),
            )?;
        }
        Ok(())
    }
    fn expr(&mut self, e: &Expr, expected: Option<&TypeExpr>) -> Result<(), PhosError> {
        self.expr_context(e, expected, false)
    }
    fn expr_context(
        &mut self,
        e: &Expr,
        expected: Option<&TypeExpr>,
        display_result: bool,
    ) -> Result<(), PhosError> {
        match e {
            Expr::Call { callee, args, .. } => {
                self.call(callee, args, expected, display_result)?;
                self.expr(callee, None)?;
                for a in args {
                    self.expr_context(
                        &a.value,
                        None,
                        matches!(callee.as_ref(),Expr::Ident(n,_) if n=="print"),
                    )?;
                }
            }
            Expr::Binary {
                left, right, op, ..
            } => {
                if let Some(ty) = ident(left).and_then(|n| self.slots.get(n))
                    && Some(ty) == ident(right).and_then(|n| self.slots.get(n))
                {
                    let bound = match op {
                        BinaryOp::Eq | BinaryOp::Ne => Some(Operator::Equal),
                        BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                            Some(Operator::Compare)
                        }
                        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul => Some(Operator::Arithmetic),
                        BinaryOp::FloorDiv | BinaryOp::Rem => Some(Operator::Integer),
                        _ => None,
                    };
                    if let Some(bound) = bound {
                        self.operator(left, bound)?;
                    }
                }
                let other = match op {
                    BinaryOp::Eq
                    | BinaryOp::Ne
                    | BinaryOp::Lt
                    | BinaryOp::Le
                    | BinaryOp::Gt
                    | BinaryOp::Ge => None,
                    _ => expected,
                };
                self.expr(left, self.hint(right).as_ref().or(other))?;
                self.expr(right, self.hint(left).as_ref().or(other))?;
            }
            Expr::Field { object, .. } => self.expr(object, None)?,
            Expr::Attach {
                expr,
                kind: AttachKind::Copy,
                ..
            } => {
                self.operator(expr, Operator::Clone)?;
                self.expr(expr, expected)?;
            }
            Expr::Try { expr, .. } => {
                // A local binding supplies the success type, the function supplies the error.
                let ret = self.func.ret.as_ref().map(|r| &r.ty);
                let result = expected.and_then(|ok| {
                    let (_, err) = crate::errors_opt::is_result_type(ret?)?;
                    Some(TypeExpr::Named {
                        path: vec!["Result".into()],
                        args: vec![ok.clone(), err.clone()],
                        span: e.span(),
                    })
                });
                self.expr(expr, result.as_ref().or(ret))?;
            }
            Expr::Unary { expr, .. } | Expr::Attach { expr, .. } | Expr::Cast(expr, _) => {
                self.expr(expr, expected)?
            }
            Expr::Format(values, _) | Expr::List(values, _) => {
                for v in values {
                    self.expr(v, None)?;
                }
            }
            Expr::Index { object, index, .. } => {
                self.expr(object, None)?;
                self.expr(index, Some(&named("Int", index.span())))?;
            }
            Expr::OrElse { expr, fallback, .. } => {
                self.expr(expr, None)?;
                self.expr(fallback, expected)?;
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                if let Some(v) = scrutinee {
                    self.expr(v, None)?;
                }
                self.arms(arms, expected)?;
            }
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                for (cond, body) in branches {
                    self.expr(cond, Some(&named("Bool", cond.span())))?;
                    self.value_block(body, expected)?;
                }
                self.value_block(else_body, expected)?;
            }
            Expr::OrMatch { expr, arms, .. } => {
                self.expr(expr, None)?;
                self.arms(arms, expected)?;
            }
            Expr::Object { head, body, .. } => {
                self.expr(head, None)?;
                self.block(body)?;
            }
            Expr::Map(pairs, _) => {
                for (k, v) in pairs {
                    self.expr(k, None)?;
                    self.expr(v, None)?;
                }
            }
            Expr::Range { start, end, .. } => {
                self.expr(start, None)?;
                self.expr(end, None)?;
            }
            _ => {}
        }
        Ok(())
    }
    fn value_block(&mut self, body: &[Stmt], expected: Option<&TypeExpr>) -> Result<(), PhosError> {
        let Some((last, rest)) = body.split_last() else {
            return Ok(());
        };
        let start = self.bindings.len();
        self.statements(rest)?;
        let result = match last {
            Stmt::Expr { expr, .. } => self.expr(expr, expected),
            other => self.block(std::slice::from_ref(other)),
        };
        self.bindings.truncate(start);
        result
    }

    pub(super) fn block(&mut self, body: &[Stmt]) -> Result<(), PhosError> {
        let start = self.bindings.len();
        self.statements(body)?;
        self.bindings.truncate(start);
        Ok(())
    }

    fn statements(&mut self, body: &[Stmt]) -> Result<(), PhosError> {
        let ret = self
            .func
            .ret
            .as_ref()
            .map(|r| crate::errors_opt::is_result_type(&r.ty).map_or(&r.ty, |(ok, _)| ok));
        for s in body {
            match s {
                Stmt::Return { value: Some(e), .. } => self.expr(e, ret)?,
                Stmt::Bind {
                    value, ty, name, ..
                } => {
                    let returned = body.iter().any(
                        |s| matches!(s,Stmt::Return{value:Some(Expr::Ident(n,_)),..} if n==name),
                    );
                    self.expr(value, ty.as_ref().or(if returned { ret } else { None }))?;
                    self.bindings
                        .push((name.clone(), ty.clone().or_else(|| self.hint(value))));
                }
                Stmt::Assign { value, ty, .. } => self.expr(value, ty.as_ref())?,
                Stmt::Expr { expr, .. }
                | Stmt::Drop { expr, .. }
                | Stmt::CompoundAssign { value: expr, .. } => self.expr(expr, None)?,
                Stmt::If {
                    branches,
                    else_body,
                    ..
                }
                | Stmt::ComptimeIf {
                    branches,
                    else_body,
                    ..
                } => {
                    for (cond, b) in branches {
                        self.expr(cond, Some(&named("Bool", cond.span())))?;
                        self.block(b)?;
                    }
                    if let Some(b) = else_body {
                        self.block(b)?;
                    }
                }
                Stmt::While { cond, body, .. } => {
                    self.expr(cond, Some(&named("Bool", cond.span())))?;
                    self.block(body)?;
                }
                Stmt::For { iter, body, .. } => {
                    self.expr(iter, None)?;
                    self.block(body)?;
                }
                Stmt::With { body, .. }
                | Stmt::Start { tasks: body, .. }
                | Stmt::Wait { tasks: body, .. } => self.block(body)?,
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    if let Some(e) = scrutinee {
                        self.expr(e, None)?;
                    }
                    self.arms(arms, None)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}
