//! Numeric contexts and flow-sensitive evidence for direct list access.
use crate::ast::*;
use crate::span::{PhosError, Span};
use std::collections::{HashMap, HashSet};

#[path = "constant_arithmetic.rs"]
mod constant_arithmetic;
use constant_arithmetic::{integer_overflow, integer_value, zero};

pub fn number(name: &str) -> Option<String> {
    let s = name.to_ascii_lowercase();
    Some(match s.as_str() {
        "int" => "i64".into(),
        "float" => "f64".into(),
        "i8" | "i16" | "i32" | "i64" | "i128" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize"
        | "f32" | "f64" => s,
        _ => return None,
    })
}
fn numeric(t: &TypeExpr) -> Option<String> {
    if let TypeExpr::Named { path, .. } = t
        && path.len() == 1
    {
        number(&path[0])
    } else {
        None
    }
}
fn bits(t: &str) -> u32 {
    t[1..].parse().unwrap_or(usize::BITS)
}
fn widens(src: &str, dst: &str) -> bool {
    if src.starts_with('i') && dst.starts_with('u') {
        return false;
    }
    bits(src) + u32::from(src.starts_with('u') && dst.starts_with('i')) <= bits(dst)
}
pub fn constant_name(n: &str) -> bool {
    n.bytes().any(|b| b.is_ascii_uppercase()) && !n.bytes().any(|b| b.is_ascii_lowercase())
}

pub fn literal(e: &Expr) -> bool {
    matches!(e, Expr::Int(..) | Expr::Float(..))
        || matches!(e,Expr::Unary{op:UnaryOp::Neg,expr,..} if literal(expr))
}
fn ident(e: &Expr) -> Option<&str> {
    if let Expr::Ident(n, _) = e {
        Some(n)
    } else {
        None
    }
}
pub fn guard(e: &Expr) -> Option<(String, String)> {
    let Expr::Binary {
        op: BinaryOp::In,
        left,
        right,
        ..
    } = e
    else {
        return None;
    };
    let Expr::Range {
        start,
        end,
        inclusive: false,
        ..
    } = right.as_ref()
    else {
        return None;
    };
    let Expr::Call { callee, args, .. } = end.as_ref() else {
        return None;
    };
    if !matches!(**start, Expr::Int(0, _)) || args.len() != 1 {
        return None;
    }
    match callee.as_ref() {
        Expr::Ident(n, _) if n == "len" => {}
        Expr::ModuleAccess { module, member, .. } if module == "list" && member == "len" => {}
        _ => return None,
    }
    Some((ident(left)?.into(), ident(&args[0].value)?.into()))
}

type Result<T> = std::result::Result<T, PhosError>;
type Signature = (Vec<Option<String>>, Option<String>);
#[derive(Clone)]
struct State<'a> {
    file: &'a str,
    functions: &'a HashMap<String, Signature>,
    types: HashMap<String, String>,
    constants: HashMap<String, Expr>,
    lengths: HashMap<String, usize>,
    guards: HashSet<(String, String)>,
    changed: HashSet<String>,
    ret: Option<String>,
    loops: usize,
    trial: bool,
}
pub fn check<'a>(
    program: &mut Program,
    file: &str,
    deps: impl Iterator<Item = (&'a str, &'a Program)>,
) -> Result<()> {
    let _timing = crate::timings::span("type-analysis");
    let mut functions = HashMap::new();
    let mut collect = |prefix: &str, p: &Program| {
        for item in &p.items {
            if let Item::Fn(f) = item {
                let key = if prefix.is_empty() {
                    f.name.clone()
                } else {
                    format!("{prefix}:{}", f.name)
                };
                let params = f
                    .params
                    .iter()
                    .filter(|p| !p.is_self)
                    .map(|p| {
                        if p.attach.is_none() {
                            p.ty.as_ref().and_then(numeric)
                        } else {
                            None
                        }
                    })
                    .collect();
                functions.insert(key, (params, f.ret.as_ref().and_then(|r| numeric(&r.ty))));
            }
        }
    };
    collect("", program);
    for (prefix, p) in deps {
        collect(prefix, p);
    }
    for item in &mut program.items {
        if let Item::Fn(f) = item {
            let mut state = State {
                file,
                functions: &functions,
                ret: f.ret.as_ref().and_then(|r| numeric(&r.ty)),
                types: HashMap::new(),
                constants: program.constants.clone(),
                trial: false,
                lengths: HashMap::new(),
                guards: HashSet::new(),
                changed: HashSet::new(),
                loops: 0,
            };
            for p in &f.params {
                state.constants.remove(&p.name);
                if let Some(t) = p.ty.as_ref().and_then(numeric) {
                    state.types.insert(p.name.clone(), t);
                }
            }
            state.block(&mut f.body)?;
        }
    }
    Ok(())
}

impl State<'_> {
    fn invalidate(&mut self, n: &str) {
        self.lengths.remove(n);
        self.guards.retain(|(i, l)| i != n && l != n);
        self.changed.insert(n.into());
    }
    fn bind(&mut self, n: &str, t: Option<String>, v: &Expr) {
        self.invalidate(n);
        self.constants.remove(n);
        self.types.remove(n);
        if let Some(t) = t {
            self.types.insert(n.into(), t);
        }
        if !matches!(v, Expr::Ident(..))
            && let Some(length) = self.known_length(v)
        {
            self.lengths.insert(n.into(), length);
        }
    }

    fn known_length(&self, value: &Expr) -> Option<usize> {
        match value {
            Expr::Embed(asset, _) => Some(asset.len),
            Expr::List(items, _) => Some(items.len()),
            Expr::Ident(name, _) => self.lengths.get(name).copied(),
            Expr::Attach {
                expr,
                kind: AttachKind::Read | AttachKind::Mut,
                ..
            } => self.known_length(expr),
            Expr::Index { index, .. } => {
                let Expr::Range {
                    start,
                    end,
                    inclusive,
                    ..
                } = index.as_ref()
                else {
                    return None;
                };
                let start = integer_value(start)?;
                let end = integer_value(end)?;
                let length = end
                    .checked_sub(start)?
                    .checked_add(i128::from(*inclusive))?;
                usize::try_from(length).ok()
            }
            _ => None,
        }
    }
    fn child_value(
        &mut self,
        body: &mut [Stmt],
        proof: Option<(String, String)>,
        expected: Option<&str>,
    ) -> Result<()> {
        let mut inner = self.clone();
        inner.changed.clear();
        if let Some(pair) = proof {
            inner.guards.insert(pair);
        }
        if let Some((last, rest)) = body.split_last_mut() {
            inner.block(rest)?;
            match last {
                Stmt::Expr { expr, .. } => {
                    inner.expr(expr, expected)?;
                }
                other => {
                    inner.block(std::slice::from_mut(other))?;
                }
            }
        }
        for n in inner.changed {
            self.invalidate(&n);
        }
        Ok(())
    }

    fn child(
        &mut self,
        body: &mut [Stmt],
        proof: Option<(String, String)>,
        vars: &[&str],
        is_loop: bool,
    ) -> Result<()> {
        let mut inner = self.clone();
        inner.changed.clear();
        for n in vars {
            inner.invalidate(n);
            inner.types.remove(*n);
            inner.constants.remove(*n);
        }
        if let Some(pair) = proof {
            inner.guards.insert(pair);
        }
        if is_loop {
            inner.loops += 1;
            // A proof from outside the loop must also survive the back edge.
            if !inner.trial && (!inner.guards.is_empty() || !inner.lengths.is_empty()) {
                let mut trial = inner.clone();
                trial.trial = true;
                trial.block(&mut body.to_vec())?;
                for n in trial.changed {
                    inner.invalidate(&n);
                }
            }
        }
        inner.block(body)?;
        for n in inner.changed {
            self.invalidate(&n);
        }
        Ok(())
    }
    fn block(&mut self, body: &mut [Stmt]) -> Result<()> {
        for stmt in body {
            match stmt {
                Stmt::Bind {
                    name, ty, value, ..
                } => {
                    let expected = ty.as_ref().and_then(numeric);
                    let t = self.expr(value, expected.as_deref())?;
                    self.bind(name, expected.or(t), value);
                    if ty.is_none() && constant_name(name) && literal(value) {
                        self.constants.insert(name.clone(), value.clone());
                    }
                }
                Stmt::Assign {
                    target, ty, value, ..
                } => {
                    let expected = ty
                        .as_ref()
                        .and_then(numeric)
                        .or_else(|| self.expr_type(target));
                    let t = self.expr(value, expected.as_deref())?;
                    if let Some(n) = ident(target) {
                        if self.constants.contains_key(n) {
                            return Err(self.error(
                                target.span(),
                                "Eine Konstante kann nicht geändert werden.",
                            ));
                        }
                        self.bind(n, expected.or(t), value);
                    } else {
                        self.expr(target, None)?;
                    }
                }
                Stmt::CompoundAssign {
                    target, value, op, ..
                } => {
                    self.expr(target, None)?;
                    self.expr(value, None)?;
                    if *op == CompoundOp::Div && zero(value) {
                        return Err(self.error(value.span(), "Division durch 0"));
                    }
                    if let Some(n) = ident(target) {
                        self.invalidate(n);
                    }
                }
                Stmt::Return { value: Some(e), .. } => {
                    self.expr(e, self.ret.clone().as_deref())?;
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
                    for (test, b) in branches {
                        self.expr(test, None)?;
                        self.child(b, guard(test), &[], false)?;
                    }
                    if let Some(b) = else_body {
                        self.child(b, None, &[], false)?;
                    }
                }
                Stmt::For {
                    iter,
                    var,
                    second,
                    body,
                    ..
                } => {
                    self.expr(iter, None)?;
                    let mut vars = vec![var.as_str()];
                    if let Some(n) = second {
                        vars.push(n);
                    }
                    self.child(body, None, &vars, true)?;
                }
                Stmt::While { cond, body, .. } => {
                    self.expr(cond, None)?;
                    self.child(body, None, &[], true)?;
                    // Each later condition is evaluated after possible mutations in the body.
                    self.expr(&mut cond.clone(), None)?;
                }
                Stmt::Break { span: s } | Stmt::Continue { span: s } if self.loops == 0 => {
                    return Err(self.error(*s, "break und continue sind nur in Schleifen erlaubt."));
                }
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    if let Some(e) = scrutinee {
                        self.expr(e, None)?;
                    }
                    self.arms(arms, None, false)?;
                }
                Stmt::Start { tasks, .. } | Stmt::Wait { tasks, .. } => self.block(tasks)?,
                Stmt::With { body, .. } => self.child(body, None, &[], false)?,
                Stmt::Expr { expr, .. } | Stmt::Drop { expr, .. } => {
                    self.expr(expr, None)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn error(&self, s: Span, msg: &str) -> PhosError {
        PhosError::new(self.file, s, msg)
    }
    fn arms(
        &mut self,
        arms: &mut [MatchArm],
        expected: Option<&str>,
        conditional_value: bool,
    ) -> Result<()> {
        let count = arms.len();
        for (i, a) in arms.iter_mut().enumerate() {
            if let Pattern::Condition(c) = &mut a.pattern {
                self.expr(c, None)?;
            }
            if matches!(a.pattern, Pattern::Wildcard(_)) && i + 1 < count {
                return Err(self.error(a.span, "Der Zweig `_:` muss am Ende stehen."));
            }
            match &mut a.body {
                MatchBody::Expr(e) => {
                    self.expr(e, expected)?;
                }
                MatchBody::Block(_) if conditional_value => {
                    return Err(
                        self.error(a.span, "Ein match:-Ausdruck braucht pro Zweig einen Wert.")
                    );
                }
                MatchBody::Block(b) => self.child(b, None, &[], false)?,
            }
        }
        Ok(())
    }
    fn expr_type(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Ident(n, _) => self.types.get(n).cloned(),
            Expr::Float(..) => Some("f64".into()),
            Expr::Cast(_, t) => Some(t.clone()),
            Expr::Unary { expr, .. } | Expr::Attach { expr, .. } => self.expr_type(expr),
            Expr::Binary {
                op: BinaryOp::Div, ..
            } => Some("f64".into()),
            Expr::Binary { left, right, .. } => {
                self.expr_type(left).or_else(|| self.expr_type(right))
            }
            Expr::Call { callee, .. } => self.signature(callee)?.1.clone(),
            Expr::If {
                branches,
                else_body,
                ..
            } => branches
                .iter()
                .map(|(_, b)| b)
                .chain(std::iter::once(else_body))
                .find_map(|b| match b.last() {
                    Some(Stmt::Expr { expr, .. }) => self.expr_type(expr),
                    _ => None,
                }),
            _ => None,
        }
    }
    fn signature(&self, e: &Expr) -> Option<&Signature> {
        let key = match e {
            Expr::Ident(n, _) => n.clone(),
            Expr::ModuleAccess { module, member, .. } => format!("{module}:{member}"),
            Expr::Field {
                field,
                inferred_variant: false,
                ..
            } => field.clone(),
            _ => return None,
        };
        self.functions.get(&key)
    }
    fn expr(&mut self, e: &mut Expr, expected: Option<&str>) -> Result<Option<String>> {
        let span = e.span();
        if let Expr::Ident(n, _) = e
            && let Some(v) = self.constants.get(n)
        {
            *e = v.clone();
        }
        if let Some(t) = expected
            && literal(e)
        {
            let (negative, magnitude) = match &*e {
                Expr::Unary { expr, .. } => (true, expr.as_ref()),
                _ => (false, &*e),
            };
            if let Expr::Float(v, _) = magnitude
                && (!t.starts_with('f')
                    || !v.is_finite()
                    || (t == "f32" && !(*v as f32).is_finite()))
            {
                return Err(self.error(span, &format!("Wert passt nicht in {}", t.to_uppercase())));
            }
            if let Expr::Int(v, s) = magnitude {
                if t.starts_with('f') {
                    let f = *v as f64;
                    if t == "f32" && !(f as f32).is_finite() {
                        return Err(self.error(span, &format!("Wert passt nicht in {t}")));
                    }
                    *e = Expr::Float(if negative { -f } else { f }, *s);
                } else {
                    let max = u128::MAX >> (128 - bits(t) + u32::from(t.starts_with('i')));
                    if (negative && t.starts_with('u')) || *v > max + u128::from(negative) {
                        return Err(
                            self.error(span, &format!("Wert passt nicht in {}", t.to_uppercase()))
                        );
                    }
                }
            }
        }
        match e {
            Expr::Binary {
                op, left, right, ..
            } => {
                let context = if matches!(
                    op,
                    BinaryOp::Add
                        | BinaryOp::Sub
                        | BinaryOp::Mul
                        | BinaryOp::FloorDiv
                        | BinaryOp::Rem
                        | BinaryOp::BitAnd
                        | BinaryOp::BitOr
                        | BinaryOp::BitXor
                ) {
                    expected
                } else {
                    None
                };
                let l = self.expr(left, context)?;
                let rhs_context = match op {
                    BinaryOp::Div | BinaryOp::Shr | BinaryOp::Shl | BinaryOp::In => None,
                    _ => context.or(l.as_deref()),
                };
                self.expr(right, rhs_context)?;
                if matches!(op, BinaryOp::Div | BinaryOp::FloorDiv | BinaryOp::Rem) && zero(right) {
                    return Err(self.error(span, "Division durch 0 ist nicht erlaubt."));
                }
            }
            Expr::Range { start, end, .. } => {
                for bound in [start, end] {
                    if self.expr(bound, None)?.is_some_and(|t| t.starts_with('f')) {
                        return Err(self.error(
                            span,
                            "Ranges benötigen diskrete Ganzzahlen, keine Float-Werte.",
                        ));
                    }
                }
            }
            Expr::Index { object, index, .. } => {
                self.expr(object, None)?;
                self.expr(index, None)?;
                let length = self.known_length(object);
                let valid = match index.as_ref() {
                    Expr::Range {
                        start,
                        end,
                        inclusive,
                        ..
                    } => {
                        if let (Some(a), Some(b)) = (integer_value(start), integer_value(end))
                            && (a < 0
                                || b < a
                                || length.is_some_and(|n| {
                                    b > n as i128 || (*inclusive && b == n as i128)
                                }))
                        {
                            return Err(
                                self.error(span, "Slice liegt außerhalb der Listengrenzen.")
                            );
                        }
                        true
                    }
                    Expr::Int(i, _) => length.is_some_and(|n| *i < n as u128),
                    Expr::Ident(i, _) => {
                        ident(object).is_some_and(|l| self.guards.contains(&(i.clone(), l.into())))
                    }
                    _ => false,
                };
                if !valid {
                    return Err(self
                        .error(span, "Indexgrenze nicht nachgewiesen.")
                        .with_hint("Nutze list:get(items, index) oder einen Guard."));
                }
            }
            Expr::Call { callee, args, .. } => {
                self.expr(callee, None)?;
                // Unknown receiver methods may change the list's length.
                if let Expr::Field {
                    object,
                    inferred_variant: false,
                    ..
                } = callee.as_ref()
                    && let Some(n) = ident(object)
                {
                    self.invalidate(n);
                }
                let sig = self.signature(callee).cloned();
                for (i, a) in args.iter_mut().enumerate() {
                    let dst = sig
                        .as_ref()
                        .and_then(|s| s.0.get(i))
                        .and_then(Option::as_deref);
                    let src = self.expr(&mut a.value, dst)?;
                    if let (Some(s), Some(t)) = (src, dst)
                        && !literal(&a.value)
                        && s != t
                        && !s.starts_with('f')
                        && !t.starts_with('f')
                    {
                        if !widens(&s, t) {
                            return Err(self.error(
                                a.span,
                                &format!("Keine verlustfreie Erweiterung von {s} nach {t}."),
                            ));
                        }
                        a.value = Expr::Cast(Box::new(a.value.clone()), t.into());
                    }
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                if let Some(v) = scrutinee {
                    self.expr(v, None)?;
                } else if !arms
                    .iter()
                    .any(|a| matches!(a.pattern, Pattern::Wildcard(_)))
                {
                    return Err(self.error(span, "match: als Ausdruck braucht einen `_:`-Zweig."));
                }
                self.arms(arms, expected, scrutinee.is_none())?;
            }
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                for (cond, body) in branches {
                    self.expr(cond, None)?;
                    self.child_value(body, guard(cond), expected)?;
                }
                self.child_value(else_body, None, expected)?;
            }
            Expr::Object { head, body, .. } => {
                self.expr(head, None)?;
                self.child(body, None, &[], false)?;
            }
            Expr::OrMatch { expr, arms, .. } => {
                self.expr(expr, None)?;
                self.arms(arms, expected, false)?;
            }
            Expr::List(xs, _) | Expr::Format(xs, _) | Expr::ForeignBlock { inputs: xs, .. } => {
                for x in xs {
                    self.expr(x, None)?;
                }
            }
            Expr::Map(pairs, _) => {
                for (k, v) in pairs {
                    self.expr(k, None)?;
                    self.expr(v, None)?;
                }
            }
            Expr::OrElse { expr, fallback, .. } => {
                self.expr(expr, None)?;
                self.expr(fallback, expected)?;
            }
            Expr::Attach { expr, kind, .. } => {
                self.expr(expr, None)?;
                if matches!(kind, AttachKind::Mut | AttachKind::Take)
                    && let Some(n) = ident(expr)
                {
                    self.invalidate(n);
                }
            }
            Expr::Unary {
                op: UnaryOp::Neg,
                expr,
                ..
            } => {
                self.expr(
                    expr,
                    if matches!(expr.as_ref(), Expr::Int(..)) {
                        None
                    } else {
                        expected
                    },
                )?;
            }
            Expr::Field {
                object: expr,
                inferred_variant: false,
                ..
            }
            | Expr::Try { expr, .. }
            | Expr::Unary { expr, .. }
            | Expr::UnitWrap(_, expr, _)
            | Expr::UnitRaw(expr, _)
            | Expr::Convert(expr, ..)
            | Expr::Cast(expr, _) => {
                self.expr(expr, None)?;
            }
            _ => {}
        }
        if matches!(e, Expr::Binary { .. } | Expr::Unary { .. })
            && expected.is_some_and(|ty| integer_overflow(e, ty))
        {
            return Err(self.error(span, "Ganzzahl-Überlauf in konstantem Ausdruck."));
        }
        Ok(self.expr_type(e))
    }
}
