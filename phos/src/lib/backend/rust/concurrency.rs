use super::*;

// A start inside a branch must outlive the branch too. Open its scope at
// function level, after the last preceding declaration, to allow borrowing.
fn has_start(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Start { .. } => true,
        Stmt::If {
            branches,
            else_body,
            ..
        } => {
            branches.iter().any(|(_, b)| b.iter().any(has_start))
                || else_body.as_ref().is_some_and(|b| b.iter().any(has_start))
        }
        Stmt::For { body, .. } | Stmt::While { body, .. } => body.iter().any(has_start),
        Stmt::Match { arms, .. } => arms
            .iter()
            .any(|arm| matches!(&arm.body, MatchBody::Block(b) if b.iter().any(has_start))),
        _ => false,
    }
}

impl Codegen {
    pub(super) fn emit_function_body(&mut self, f: &FnDecl) {
        self.task_error = match &f.ret {
            Some(ReturnType {
                ty: TypeExpr::Named { args, .. },
                ..
            }) if self.current_fn_returns_result && args.len() == 2 => self.lower_type(&args[1]),
            _ => "std::convert::Infallible".into(),
        };
        // An empty success belongs inside the innermost continuation, where
        // a fallible task may be the function's very last statement.
        let unit_result = self.current_fn_returns_result
            && matches!(&f.ret, Some(ReturnType { ty: TypeExpr::Named { args, .. }, .. })
                if matches!(args.first(), Some(TypeExpr::Named { path, .. }) if path == &["None"]))
            && !matches!(f.body.last(), Some(Stmt::Return { .. }));
        let Some(first) = f.body.iter().position(has_start) else {
            for stmt in &f.body {
                self.emit_stmt(stmt);
            }
            if unit_result {
                self.emit_line(f.span, "Ok(())");
            }
            return;
        };
        for stmt in &f.body[..first] {
            self.emit_stmt(stmt);
        }
        self.emit_line(
            f.span,
            &format!(
                "let __hl_start = phos_runtime::prelude::TaskGroup::<{}>::new();",
                self.task_error
            ),
        );
        self.emit_line(f.span, "let __hl_result =");
        self.emit_started_body(&f.body[first..], f.span, unit_result);
        self.emit_line(f.span, ";");
        if self.current_fn_returns_result {
            self.emit_line(f.span, "__hl_start.finish()?;");
        }
        self.emit_line(f.span, "__hl_result");
    }

    // Later starts can borrow values created by the continuation. Each
    // nested scope ends at the same function exit, including return and ?.
    fn emit_started_body(&mut self, body: &[Stmt], span: Span, unit_result: bool) {
        self.emit_line(span, "std::thread::scope(|__hl_scope| {");
        self.indent += 1;
        if self.current_fn_returns_result {
            self.emit_line(span, "__hl_start.continue_with(|| {");
            self.indent += 1;
        }
        self.emit_stmt(&body[0]);
        let rest = &body[1..];
        let split = rest.iter().position(has_start).unwrap_or(rest.len());
        for stmt in &rest[..split] {
            self.emit_stmt(stmt);
        }
        if split < rest.len() {
            self.emit_started_body(&rest[split..], span, unit_result);
        } else if unit_result {
            self.emit_line(span, "Ok(())");
        }
        if self.current_fn_returns_result {
            self.indent -= 1;
            self.emit_line(span, "})");
        }
        self.indent -= 1;
        self.emit_line(span, "})");
    }

    pub(super) fn emit_tasks(&mut self, tasks: &[Stmt], wait: bool) {
        for (i, task) in tasks.iter().enumerate() {
            let (expr, span, binding) = match task {
                Stmt::Bind { value, span, .. } => (value, *span, true),
                Stmt::Expr { expr, span } => (expr, *span, false),
                _ => unreachable!("checked task"),
            };
            self.task_inputs = Some(Default::default());
            let mut value = self.lower_expr(expr);
            if !binding
                && matches!(expr, Expr::Call { callee,.. } if matches!(callee.as_ref(),Expr::Ident(n,_) if n=="Err"))
            {
                value = format!("{{ let failure: Result<(), _> = {value}; failure }}");
            }
            let inputs = self.task_inputs.take().unwrap();
            let (handle, group) = if wait {
                (format!("let __hl_handle{i} = "), "__hl_wait")
            } else {
                (String::new(), "__hl_start")
            };
            let discard = if binding { "" } else { ".map(|_| ())" };
            self.emit_line(span, &format!("{handle}{{"));
            self.indent += 1;
            self.emit_line(span, &format!("let __hl_group = &{group};"));
            // Only immutable references enter a task, even for an implicit
            // method receiver. A branch/iteration local can expire before
            // function exit, so start needs its own snapshot in that case.
            let mut snapshots = Vec::new();
            for name in inputs {
                if !wait && self.scopes.iter().skip(1).any(|s| s.contains_key(&name)) {
                    self.emit_line(
                        span,
                        &format!("let __hl_owned_{name} = Clone::clone(&{name});"),
                    );
                    snapshots.push(name);
                } else {
                    self.emit_line(span, &format!("let __hl_input_{name} = &{name};"));
                }
            }
            self.emit_line(span, "__hl_scope.spawn(move || __hl_group.run(|| {");
            self.indent += 1;
            for name in snapshots {
                self.emit_line(
                    span,
                    &format!("let __hl_input_{name} = &__hl_owned_{name};"),
                );
            }
            self.emit_line(span, "use phos_runtime::prelude::PlainTask as _;");
            self.emit_line(
                span,
                &format!("phos_runtime::prelude::TaskValue({value}).resolve(){discard}"),
            );
            self.indent -= 1;
            self.emit_line(span, "}))");
            self.indent -= 1;
            self.emit_line(span, "};");
        }
    }

    pub(super) fn emit_wait(&mut self, tasks: &[Stmt], span: Span) {
        self.emit_line(
            span,
            &format!(
                "let __hl_wait = phos_runtime::prelude::TaskGroup::<{}>::new();",
                self.task_error
            ),
        );
        self.emit_line(span, "let __hl_values = std::thread::scope(|__hl_scope| {");
        self.indent += 1;
        self.emit_tasks(tasks, true);
        self.emit_line(span, "(");
        for i in 0..tasks.len() {
            self.emit_line(span, &format!("__hl_handle{i}.join().unwrap(),"));
        }
        self.emit_line(span, ")");
        self.indent -= 1;
        self.emit_line(span, "});");
        let propagate = if self.current_fn_returns_result {
            "?"
        } else {
            ".unwrap()"
        };
        self.emit_line(span, &format!("__hl_wait.finish(){propagate};"));
        for (i, task) in tasks.iter().enumerate() {
            if let Stmt::Bind {
                name,
                ty,
                value,
                span,
                ..
            } = task
            {
                self.declare_binding(
                    name,
                    ty.clone().or_else(|| self.infer_expr_type(value)),
                    value,
                    VarMode::Owned,
                );
                let annotation = ty
                    .as_ref()
                    .map(|t| format!(": {}", self.lower_type(t)))
                    .unwrap_or_default();
                self.emit_line(
                    *span,
                    &format!("let {name}{annotation} = __hl_values.{i}.unwrap();"),
                );
            }
        }
    }
}
