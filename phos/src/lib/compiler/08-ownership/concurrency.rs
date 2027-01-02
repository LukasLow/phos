//! Validate task boundaries before either backend sees the program.
use crate::ast::*;
use crate::span::{PhosError, Span};
use std::collections::HashSet;

type Names = HashSet<String>;
type Check = Result<(), PhosError>;

pub fn check(program: &Program, file: &str) -> Check {
    for item in &program.items {
        if let Item::Fn(f) = item {
            let names = f.params.iter().map(|p| p.name.clone()).collect();
            block(file, &f.body, names)?;
        }
    }
    Ok(())
}

pub(crate) fn pattern_names(pattern: &Pattern, names: &mut Names) {
    match pattern {
        Pattern::Ident(name, _) => {
            names.insert(name.clone());
        }
        Pattern::Variant { bindings, .. } => {
            for binding in bindings {
                pattern_names(binding, names);
            }
        }
        _ => {}
    }
}

fn block(file: &str, body: &[Stmt], mut names: Names) -> Check {
    for stmt in body {
        match stmt {
            Stmt::Bind { name, .. }
            | Stmt::Assign {
                target: Expr::Ident(name, _),
                ..
            } => {
                names.insert(name.clone());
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
                for (_, body) in branches {
                    block(file, body, names.clone())?;
                }
                if let Some(body) = else_body {
                    block(file, body, names.clone())?;
                }
            }
            Stmt::For {
                var, second, body, ..
            } => {
                let mut inner = names.clone();
                inner.insert(var.clone());
                inner.extend(second.iter().cloned());
                block(file, body, inner)?;
            }
            Stmt::With { body, .. } | Stmt::While { body, .. } => block(file, body, names.clone())?,
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    if let MatchBody::Block(body) = &arm.body {
                        let mut inner = names.clone();
                        pattern_names(&arm.pattern, &mut inner);
                        block(file, body, inner)?;
                    }
                }
            }
            Stmt::Start { tasks, .. } | Stmt::Wait { tasks, .. } => {
                let mut exports = Names::new();
                // Gather every name first so forward dependencies fail too.
                for task in tasks {
                    if let Stmt::Bind { name, span, .. } = task {
                        if matches!(stmt, Stmt::Start { .. }) {
                            return Err(PhosError::new(
                                file,
                                *span,
                                "`start:` erlaubt keine Bindungen. Verwende `wait:` für Ergebnisse.",
                            ));
                        }
                        if names.contains(name) || !exports.insert(name.clone()) {
                            return Err(PhosError::new(
                                file,
                                *span,
                                format!(
                                    "`wait:` darf die bestehende Variable `{name}` nicht verdecken."
                                ),
                            ));
                        }
                    }
                }
                let mut previous = None;
                for task in tasks {
                    if let Stmt::Bind { span, .. } | Stmt::Expr { span, .. } = task
                        && previous.replace(span.line) == Some(span.line)
                    {
                        return Err(PhosError::new(
                            file,
                            *span,
                            "Nur eine Aufgabe pro Zeile in `start:` und `wait:`.",
                        ));
                    }
                    match task {
                        Stmt::Bind { value, .. } | Stmt::Expr { expr: value, .. } => {
                            read(file, value, &exports)?
                        }
                        Stmt::Assign { span, .. }
                        | Stmt::CompoundAssign { span, .. }
                        | Stmt::Drop { span, .. } => return Err(write_error(file, *span)),
                        Stmt::With { span, .. }
                        | Stmt::Break { span }
                        | Stmt::Continue { span }
                        | Stmt::ComptimeIf { span, .. }
                        | Stmt::If { span, .. }
                        | Stmt::While { span, .. }
                        | Stmt::For { span, .. }
                        | Stmt::Match { span, .. }
                        | Stmt::Start { span, .. }
                        | Stmt::Wait { span, .. }
                        | Stmt::Extern { span, .. }
                        | Stmt::Return { span, .. } => return Err(multiline(file, *span)),
                    }
                }
                names.extend(exports);
            }
            _ => {}
        }
    }
    Ok(())
}

fn write_error(file: &str, span: Span) -> PhosError {
    PhosError::new(
        file,
        span,
        "In `start:` und `wait:` sind äußere Variablen nur lesbar. Keine Zuweisung, kein `!mut`, `!take` oder `!drop`.",
    )
}

pub(crate) fn multiline(file: &str, span: Span) -> PhosError {
    PhosError::new(
        file,
        span,
        "Jede Zeile in `start:` oder `wait:` ist eine Aufgabe. Bitte lagere mehrzeilige Aufgaben in eine kleine Funktion aus.",
    )
}

fn read(file: &str, expr: &Expr, exports: &Names) -> Check {
    let visit = |e| read(file, e, exports);
    match expr {
        Expr::Ident(name, span) if exports.contains(name) => {
            return Err(PhosError::new(
                file,
                *span,
                format!(
                    "Abhängigkeit zwischen Aufgaben: `{name}` ist erst nach `wait:` verfügbar."
                ),
            ));
        }
        Expr::Attach {
            kind: AttachKind::Mut | AttachKind::Take | AttachKind::Drop | AttachKind::Pub,
            span,
            ..
        } => return Err(write_error(file, *span)),
        Expr::OrMatch { span, .. }
        | Expr::Object { span, .. }
        | Expr::Match { span, .. }
        | Expr::If { span, .. }
        | Expr::ForeignBlock { span, .. } => {
            return Err(multiline(file, *span));
        }
        Expr::Map(pairs, _) => {
            for (k, v) in pairs {
                visit(k)?;
                visit(v)?;
            }
        }
        Expr::Quantity { .. } | Expr::UnitNumber(..) | Expr::Embed(..) => {}
        Expr::Cast(e, _) | Expr::UnitWrap(_, e, _) | Expr::UnitRaw(e, _) | Expr::Convert(e, ..) => {
            visit(e)?
        }
        Expr::Format(items, _) | Expr::List(items, _) => {
            for item in items {
                visit(item)?;
            }
        }
        Expr::Call { callee, args, .. } => {
            visit(callee)?;
            for arg in args {
                visit(&arg.value)?;
            }
        }
        Expr::Field { object: expr, .. }
        | Expr::Unary { expr, .. }
        | Expr::Try { expr, .. }
        | Expr::Attach { expr, .. } => visit(expr)?,
        Expr::Index {
            object: left,
            index: right,
            ..
        }
        | Expr::Range {
            start: left,
            end: right,
            ..
        }
        | Expr::Binary { left, right, .. }
        | Expr::OrElse {
            expr: left,
            fallback: right,
            ..
        } => {
            visit(left)?;
            visit(right)?;
        }
        Expr::Ident(..)
        | Expr::Int(..)
        | Expr::WideNumber(..)
        | Expr::Float(..)
        | Expr::Bool(..)
        | Expr::Str(..)
        | Expr::ModuleAccess { .. } => {}
    }
    Ok(())
}
