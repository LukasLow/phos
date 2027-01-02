//! Numeric contexts and flow-sensitive evidence for direct list access.
use crate::ast::*;
use crate::span::{PhosError, Span};
use std::collections::{HashMap, HashSet};

#[path = "constant_arithmetic.rs"]
mod constant_arithmetic;
pub(crate) use constant_arithmetic::zero;
use constant_arithmetic::{integer_overflow, integer_value};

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
// A place contains only identifiers and field projections. Calls and indexing
// can return a different value when evaluated again and cannot identify a proof.
fn place(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident(name, _) => Some(name.clone()),
        Expr::Field {
            object,
            field,
            inferred_variant: false,
            ..
        } => Some(format!("{}.{field}", place(object)?)),
        _ => None,
    }
}

fn affected(path: &str, write: &str) -> bool {
    path == write
        || path
            .strip_prefix(write)
            .is_some_and(|suffix| suffix.starts_with('.'))
}

fn length_of(expr: &Expr) -> Option<String> {
    let Expr::Call { callee, args, .. } = expr else {
        return None;
    };
    let [arg] = args.as_slice() else { return None };
    match callee.as_ref() {
        Expr::Ident(n, _) if n == "len" => {}
        _ => return None,
    }
    place(&arg.value)
}

fn range_end(expr: &Expr) -> Option<&Expr> {
    let Expr::Range {
        start,
        end,
        inclusive: false,
        ..
    } = expr
    else {
        return None;
    };
    if !matches!(**start, Expr::Int(_, _)) {
        return None;
    }
    Some(end)
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
enum Index {
    Place(String),
    Literal(u128),
}

impl Index {
    fn from_expr(expr: &Expr) -> Option<Self> {
        match expr {
            Expr::Int(n, _) => Some(Self::Literal(*n)),
            _ => place(expr).map(Self::Place),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
enum Bound {
    Contains { list: String, index: Index },
    AtLeast { list: String, size: u128 },
}

impl Bound {
    fn survives(&self, write: &str) -> bool {
        match self {
            Self::Contains { list, index } => {
                !affected(list, write)
                    && !matches!(index, Index::Place(name) if affected(name, write))
            }
            Self::AtLeast { list, .. } => !affected(list, write),
        }
    }
}

pub(crate) fn is_index_guard(e: &Expr) -> bool {
    matches!(e, Expr::Binary { op: BinaryOp::In, left, right, .. }
        if range_end(right).and_then(length_of).is_some() && Index::from_expr(left).is_some())
}

type Result<T> = std::result::Result<T, PhosError>;
type Signature = (Vec<Option<String>>, Option<String>);
#[derive(Clone)]
struct State<'a> {
    file: &'a str,
    functions: &'a Signatures,
    dependencies: &'a Signatures,
    types: HashMap<String, String>,
    constants: HashMap<String, Expr>,
    lengths: HashMap<String, usize>,
    guards: HashSet<Bound>,
    length_aliases: HashMap<String, String>,
    changed: HashSet<String>,
    ret: Option<String>,
    loops: usize,
    trial: bool,
}
// Keep the finalized, preceding modules' numeric signatures once. The
// import-order and duplicate-key behavior is identical to collecting all
// preceding programs afresh; each caller adds modules in analysis order.
#[derive(Default)]
pub(crate) struct Signatures(HashMap<String, Signature>);

impl Signatures {
    pub(crate) fn add_dependency(&mut self, prefix: &str, program: &Program) {
        let _timing = crate::timings::span("type-analysis");
        self.add_module(prefix, program);
    }

    fn add_module(&mut self, prefix: &str, program: &Program) {
        for item in &program.items {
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
                self.0
                    .insert(key, (params, f.ret.as_ref().and_then(|r| numeric(&r.ty))));
            }
        }
    }

    fn lookup<'a>(&'a self, local: &'a Self, key: &str) -> Option<&'a Signature> {
        // The original table inserted local declarations first and dependency
        // declarations afterward. Preserve last-definition precedence.
        self.0.get(key).or_else(|| local.0.get(key))
    }
}

pub(crate) fn check(program: &mut Program, file: &str, dependencies: &Signatures) -> Result<()> {
    let _timing = crate::timings::span("type-analysis");
    let mut functions = Signatures::default();
    functions.add_module("", program);
    for item in &mut program.items {
        if let Item::Fn(f) = item {
            let mut state = State {
                file,
                functions: &functions,
                dependencies,
                ret: f.ret.as_ref().and_then(|r| numeric(&r.ty)),
                types: HashMap::new(),
                constants: program.constants.clone(),
                trial: false,
                lengths: HashMap::new(),
                guards: HashSet::new(),
                length_aliases: HashMap::new(),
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
        self.guards.retain(|proof| proof.survives(n));
        self.length_aliases
            .retain(|alias, list| alias != n && !affected(list, n));
        self.changed.insert(n.into());
    }
    fn bind(&mut self, n: &str, t: Option<String>, v: &Expr) {
        self.invalidate(n);
        if let Some(list) = length_of(v)
            && !affected(&list, n)
        {
            self.length_aliases.insert(n.to_owned(), list);
        }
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
    fn measured_list(&self, size: &Expr) -> Option<String> {
        length_of(size).or_else(|| self.length_aliases.get(ident(size)?).cloned())
    }

    fn bound(&self, test: &Expr, positive: bool) -> Option<Bound> {
        if let Expr::Unary {
            op: UnaryOp::Not,
            expr,
            ..
        } = test
        {
            return self.bound(expr, !positive);
        }
        let Expr::Binary {
            op, left, right, ..
        } = test
        else {
            return None;
        };
        if matches!(
            (op, positive),
            (BinaryOp::In, true) | (BinaryOp::NotIn, false)
        ) {
            return Some(Bound::Contains {
                list: self.measured_list(range_end(right)?)?,
                index: Index::from_expr(left)?,
            });
        }
        let Expr::Int(n, _) = **right else {
            return None;
        };
        let list = self.measured_list(left)?;
        let size = match (op, positive) {
            (BinaryOp::Eq, false) | (BinaryOp::Ne, true) if n == 0 => 1,
            (BinaryOp::Eq | BinaryOp::Ge, true) | (BinaryOp::Ne | BinaryOp::Lt, false) => n,
            (BinaryOp::Gt, true) | (BinaryOp::Le, false) => n.checked_add(1)?,
            _ => return None,
        };
        Some(Bound::AtLeast { list, size })
    }

    fn condition(&mut self, test: &mut Expr) -> Result<Vec<Bound>> {
        // The RHS is evaluated only if the LHS was true. A mutation in
        // the RHS must also revoke proofs established by the LHS.
        if let Expr::Binary {
            op: BinaryOp::And,
            left,
            right,
            ..
        } = test
        {
            let mut proofs = self.condition(left)?;
            let mut rhs = self.clone();
            rhs.changed.clear();
            rhs.guards.extend(proofs.iter().cloned());
            let more = rhs.condition(right)?;
            for write in rhs.changed {
                self.invalidate(&write);
                proofs.retain(|proof| proof.survives(&write));
            }
            proofs.extend(more);
            return Ok(proofs);
        }
        self.expr(test, None)?;
        Ok(self.bound(test, true).into_iter().collect())
    }

    fn proven(&self, object: &Expr, index: &Expr) -> bool {
        let (Some(list), Some(index)) = (place(object), Index::from_expr(index)) else {
            return false;
        };
        self.guards.iter().any(|proof| match proof {
            Bound::Contains { list: l, index: i } => *l == list && *i == index,
            Bound::AtLeast { list: l, size } => {
                *l == list && matches!(index, Index::Literal(n) if n < *size)
            }
        })
    }

    fn child_value(
        &mut self,
        body: &mut [Stmt],
        proofs: Vec<Bound>,
        expected: Option<&str>,
    ) -> Result<()> {
        let mut inner = self.clone();
        inner.changed.clear();
        inner.guards.extend(proofs);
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
        proofs: Vec<Bound>,
        vars: &[&str],
        loop_condition: Option<&Expr>,
    ) -> Result<()> {
        let mut inner = self.clone();
        inner.changed.clear();
        for n in vars {
            inner.invalidate(n);
            inner.types.remove(*n);
            inner.constants.remove(*n);
        }
        inner.guards.extend(proofs);
        if !vars.is_empty() || loop_condition.is_some() {
            inner.loops += 1;
            // A proof from outside the loop must also survive the back edge.
            if !inner.trial
                && (!inner.guards.is_empty()
                    || !inner.lengths.is_empty()
                    || !inner.length_aliases.is_empty())
            {
                let mut trial = inner.clone();
                trial.trial = true;
                // Loop variables are freshly bound on every iteration.
                trial.changed.clear();
                trial.block(&mut body.to_vec())?;
                for n in trial.changed {
                    inner.invalidate(&n);
                }
                // A while loop rechecks its condition after every back edge.
                // A for loop computes its range only once.
                if let Some(test) = loop_condition {
                    let renewed = inner.condition(&mut test.clone())?;
                    inner.guards.extend(renewed);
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
                        if let Some(path) = place(target) {
                            self.invalidate(&path);
                        }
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
                    if let Some(path) = place(target) {
                        self.invalidate(&path);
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
                    let mut negative = None;
                    let single = branches.len() == 1;
                    for (test, b) in branches {
                        let proofs = self.condition(test)?;
                        if single
                            && matches!(
                                b.last(),
                                Some(
                                    Stmt::Return { .. }
                                        | Stmt::Break { .. }
                                        | Stmt::Continue { .. }
                                )
                            )
                        {
                            negative = self.bound(test, false);
                        }
                        self.child(b, proofs, &[], None)?;
                    }
                    if let Some(b) = else_body {
                        self.child(b, vec![], &[], None)?;
                    } else if let Some(proof) = negative {
                        self.guards.insert(proof);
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
                    if let Some(n) = second.as_ref() {
                        vars.push(n);
                    }
                    let proof = range_end(iter)
                        .and_then(|end| self.measured_list(end))
                        .filter(|list| second.is_none() && !affected(list, var))
                        .map(|list| Bound::Contains {
                            list,
                            index: Index::Place(var.clone()),
                        });
                    self.child(body, proof.into_iter().collect(), &vars, None)?;
                }
                Stmt::While { cond, body, .. } => {
                    let proofs = self.condition(cond)?;
                    self.child(body, proofs, &[], Some(cond))?;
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
                Stmt::With { body, .. } => self.child(body, vec![], &[], None)?,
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
            let mut arm = self.clone();
            arm.changed.clear();
            let mut bindings = HashSet::new();
            crate::concurrency_check::pattern_names(&a.pattern, &mut bindings);
            for name in &bindings {
                arm.invalidate(name);
                arm.types.remove(name);
                arm.constants.remove(name);
            }
            match &mut a.body {
                MatchBody::Expr(e) => {
                    arm.expr(e, expected)?;
                }
                MatchBody::Block(_) if conditional_value => {
                    return Err(
                        self.error(a.span, "Ein match:-Ausdruck braucht pro Zweig einen Wert.")
                    );
                }
                MatchBody::Block(b) => arm.block(b)?,
            }
            for write in arm.changed {
                self.invalidate(&write);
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
        self.dependencies.lookup(self.functions, &key)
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
                    || !v.native.is_finite()
                    || (t == "f32" && !(v.native as f32).is_finite()))
            {
                return Err(self.error(span, &format!("Wert passt nicht in {}", t.to_uppercase())));
            }
            if let Expr::Int(v, s) = magnitude {
                if t.starts_with('f') {
                    let f = *v as f64;
                    if t == "f32" && !(f as f32).is_finite() {
                        return Err(self.error(span, &format!("Wert passt nicht in {t}")));
                    }
                    let native = if negative { -f } else { f };
                    *e = Expr::Float(
                        FloatLiteral {
                            native,
                            digits: native.to_string(),
                        },
                        *s,
                    );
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
                op: BinaryOp::And, ..
            } => {
                self.condition(e)?;
            }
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
                    Expr::Int(i, _) if length.is_some_and(|n| *i < n as u128) => true,
                    _ => self.proven(object, index),
                };
                if !valid {
                    return Err(self
                        .error(span, "Indexgrenze nicht nachgewiesen.")
                        .with_hint(r#"Prüfe zuerst `if index in 0..len(items):`. Mit `import "data_list" as list` kannst du auch `list:get(items, index)` nutzen."#));
                }
            }
            Expr::Call { callee, args, .. } => {
                self.expr(callee, None)?;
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
                // Evaluate arguments before invalidating a method receiver.
                if let Expr::Field {
                    object,
                    inferred_variant: false,
                    ..
                } = callee.as_ref()
                    && let Some(path) = place(object)
                {
                    self.invalidate(&path);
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
                    let proofs = self.condition(cond)?;
                    self.child_value(body, proofs, expected)?;
                }
                self.child_value(else_body, vec![], expected)?;
            }
            Expr::Object { head, body, .. } => {
                self.expr(head, None)?;
                self.child(body, vec![], &[], None)?;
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
                    && let Some(path) = place(expr)
                {
                    self.invalidate(&path);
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

#[cfg(test)]
mod signature_tests {
    use super::*;

    fn program(source: &str) -> Program {
        let tokens = crate::lexer::lex(source, "test.phos").unwrap();
        crate::parser::parse(tokens, "test.phos").unwrap()
    }

    #[test]
    fn signatures_keep_namespaces_and_last_insert_precedence() {
        let integer = program("def same(value Int) -> Int:\n    return value\n");
        let float = program("def same(value Float) -> Float:\n    return value\n");
        let mut local = Signatures::default();
        local.add_module("", &integer);
        let mut dependencies = Signatures::default();
        dependencies.add_module("first", &integer);
        dependencies.add_module("second", &float);
        let int = (vec![Some("i64".to_owned())], Some("i64".to_owned()));
        let float_sig = (vec![Some("f64".to_owned())], Some("f64".to_owned()));
        assert_eq!(dependencies.lookup(&local, "same"), Some(&int));
        assert_eq!(dependencies.lookup(&local, "first:same"), Some(&int));
        assert_eq!(dependencies.lookup(&local, "second:same"), Some(&float_sig));
        assert_eq!(dependencies.lookup(&local, "missing:same"), None);

        // A repeated exact key, including an empty prefix supplied to the
        // signature collector, must still use the last dependency.
        dependencies.add_module("first", &float);
        dependencies.add_module("", &float);
        assert_eq!(dependencies.lookup(&local, "first:same"), Some(&float_sig));
        assert_eq!(dependencies.lookup(&local, "same"), Some(&float_sig));
        assert_eq!(dependencies.lookup(&local, "second:same"), Some(&float_sig));
    }

    #[test]
    fn signatures_select_the_right_module_for_numeric_diagnostics() {
        let first = program("def same(value I8) -> I8:\n    return value\n");
        let second = program("def same(value I16) -> I16:\n    return value\n");
        let mut dependencies = Signatures::default();
        dependencies.add_dependency("first", &first);
        dependencies.add_dependency("second", &second);
        let source = "def main():\n    second:same(128)\n    first:same(128)\n";
        let mut caller = program(source);
        let error = check(&mut caller, "test.phos", &dependencies).unwrap_err();
        assert_eq!(error.span.line, 3);
        assert!(error.render(source).contains("Wert passt nicht in I8"));
    }
}
