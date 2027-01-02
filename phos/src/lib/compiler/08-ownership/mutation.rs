use std::collections::HashSet;

use crate::ast::*;

pub(crate) fn root_ident(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident(name, _) => Some(name.clone()),
        Expr::Field { object, .. } | Expr::Index { object, .. } => root_ident(object),
        _ => None,
    }
}

pub(crate) fn collect_mutated_roots(
    stmts: &[Stmt],
    is_mutating_method: &impl Fn(&Expr, &str) -> bool,
) -> HashSet<String> {
    let mut out = HashSet::new();
    for s in stmts {
        collect_mutated_roots_stmt(s, is_mutating_method, &mut out);
    }
    out
}

fn collect_mutated_roots_stmt(
    stmt: &Stmt,
    is_mutating_method: &impl Fn(&Expr, &str) -> bool,
    out: &mut HashSet<String>,
) {
    match stmt {
        Stmt::Assign { target, value, .. } | Stmt::CompoundAssign { target, value, .. } => {
            if let Some(t) = root_ident(target) {
                out.insert(t);
            }
            collect_mutated_roots_expr(value, is_mutating_method, out);
        }
        Stmt::Bind { value, .. } | Stmt::Expr { expr: value, .. } => {
            collect_mutated_roots_expr(value, is_mutating_method, out);
        }
        Stmt::Return { value: Some(v), .. } => {
            collect_mutated_roots_expr(v, is_mutating_method, out);
        }
        Stmt::Drop { expr, .. } => {
            if let Some(t) = root_ident(expr) {
                out.insert(t);
            }
        }
        Stmt::ComptimeIf {
            branches,
            else_body,
            ..
        }
        | Stmt::If {
            branches,
            else_body,
            ..
        } => {
            for (c, b) in branches {
                collect_mutated_roots_expr(c, is_mutating_method, out);
                for st in b {
                    collect_mutated_roots_stmt(st, is_mutating_method, out);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    collect_mutated_roots_stmt(st, is_mutating_method, out);
                }
            }
        }
        Stmt::While { cond, body, .. } => {
            collect_mutated_roots_expr(cond, is_mutating_method, out);
            for st in body {
                collect_mutated_roots_stmt(st, is_mutating_method, out);
            }
        }
        Stmt::For { iter, body, .. } => {
            collect_mutated_roots_expr(iter, is_mutating_method, out);
            for st in body {
                collect_mutated_roots_stmt(st, is_mutating_method, out);
            }
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            if let Some(e) = scrutinee {
                collect_mutated_roots_expr(e, is_mutating_method, out);
            }
            for a in arms {
                if let Pattern::Condition(cond) = &a.pattern {
                    collect_mutated_roots_expr(cond, is_mutating_method, out);
                }
                match &a.body {
                    MatchBody::Expr(e) => {
                        collect_mutated_roots_expr(e, is_mutating_method, out);
                    }
                    MatchBody::Block(b) => {
                        for st in b {
                            collect_mutated_roots_stmt(st, is_mutating_method, out);
                        }
                    }
                }
            }
        }
        Stmt::With { name, body, .. } => {
            out.insert(name.clone());
            for st in body {
                collect_mutated_roots_stmt(st, is_mutating_method, out);
            }
        }
        Stmt::Start { tasks, .. } | Stmt::Wait { tasks, .. } => {
            for st in tasks {
                collect_mutated_roots_stmt(st, is_mutating_method, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn collect_mutated_roots_expr(
    expr: &Expr,
    is_mutating_method: &impl Fn(&Expr, &str) -> bool,
    out: &mut HashSet<String>,
) {
    match expr {
        Expr::Attach { expr, kind, .. } => {
            if matches!(
                kind,
                AttachKind::Mut | AttachKind::Take | AttachKind::Drop | AttachKind::Pub
            ) && let Some(t) = root_ident(expr)
            {
                out.insert(t);
            }
            collect_mutated_roots_expr(expr, is_mutating_method, out);
        }
        Expr::Call { callee, args, .. } => {
            if let Expr::Field { object, field, .. } = callee.as_ref()
                && is_mutating_method(object, field)
                && let Some(root) = root_ident(object)
            {
                out.insert(root);
            }
            collect_mutated_roots_expr(callee, is_mutating_method, out);
            for a in args {
                collect_mutated_roots_expr(&a.value, is_mutating_method, out);
            }
        }
        Expr::Field { object, .. } => {
            collect_mutated_roots_expr(object, is_mutating_method, out);
        }
        Expr::Index { object, index, .. } => {
            collect_mutated_roots_expr(object, is_mutating_method, out);
            collect_mutated_roots_expr(index, is_mutating_method, out);
        }
        Expr::Cast(e, _) | Expr::UnitWrap(_, e, _) | Expr::UnitRaw(e, _) | Expr::Convert(e, ..) => {
            collect_mutated_roots_expr(e, is_mutating_method, out)
        }
        Expr::Map(pairs, _) => {
            for (k, v) in pairs {
                collect_mutated_roots_expr(k, is_mutating_method, out);
                collect_mutated_roots_expr(v, is_mutating_method, out);
            }
        }
        Expr::Format(items, _) | Expr::List(items, _) => {
            for it in items {
                collect_mutated_roots_expr(it, is_mutating_method, out);
            }
        }
        Expr::Range { start, end, .. } => {
            collect_mutated_roots_expr(start, is_mutating_method, out);
            collect_mutated_roots_expr(end, is_mutating_method, out);
        }
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } => {
            collect_mutated_roots_expr(expr, is_mutating_method, out);
        }
        Expr::Binary { left, right, .. } => {
            collect_mutated_roots_expr(left, is_mutating_method, out);
            collect_mutated_roots_expr(right, is_mutating_method, out);
        }
        Expr::OrElse { expr, fallback, .. } => {
            collect_mutated_roots_expr(expr, is_mutating_method, out);
            collect_mutated_roots_expr(fallback, is_mutating_method, out);
        }
        Expr::OrMatch { expr, arms, .. } => {
            collect_mutated_roots_expr(expr, is_mutating_method, out);
            for a in arms {
                if let Pattern::Condition(cond) = &a.pattern {
                    collect_mutated_roots_expr(cond, is_mutating_method, out);
                }
                match &a.body {
                    MatchBody::Expr(e) => {
                        collect_mutated_roots_expr(e, is_mutating_method, out);
                    }
                    MatchBody::Block(b) => {
                        for st in b {
                            collect_mutated_roots_stmt(st, is_mutating_method, out);
                        }
                    }
                }
            }
        }
        Expr::If {
            branches,
            else_body,
            ..
        } => {
            for (condition, body) in branches {
                collect_mutated_roots_expr(condition, is_mutating_method, out);
                out.extend(collect_mutated_roots(body, is_mutating_method));
            }
            out.extend(collect_mutated_roots(else_body, is_mutating_method));
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            if let Some(e) = scrutinee {
                collect_mutated_roots_expr(e, is_mutating_method, out);
            }
            for a in arms {
                if let Pattern::Condition(cond) = &a.pattern {
                    collect_mutated_roots_expr(cond, is_mutating_method, out);
                }
                match &a.body {
                    MatchBody::Expr(e) => {
                        collect_mutated_roots_expr(e, is_mutating_method, out);
                    }
                    MatchBody::Block(b) => {
                        for st in b {
                            collect_mutated_roots_stmt(st, is_mutating_method, out);
                        }
                    }
                }
            }
        }
        Expr::ForeignBlock { inputs, .. } => {
            for inp in inputs {
                collect_mutated_roots_expr(inp, is_mutating_method, out);
            }
        }
        _ => {}
    }
}
