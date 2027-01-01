//! Resolve unit declarations, check dimensions and lower to primitive operations.
use crate::ast::*;
use crate::codegen::ModuleApi;
use crate::span::{PhosError, Span};
use std::collections::{BTreeMap, HashMap};

type Result<T> = std::result::Result<T, PhosError>;
type Powers = BTreeMap<String, i32>;
type Scope = HashMap<String, String>;
type Signature = (Vec<String>, String);

/// Only declared dimensions and public function boundaries cross modules.
/// The powers use the defining file to distinguish unrelated base types.
#[derive(Clone, Debug, Default)]
pub(crate) struct UnitApi {
    declared: BTreeMap<String, (Dimension, Vec<Scale>)>,
    functions: HashMap<String, Signature>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Dimension {
    repr: String,
    powers: Powers,
}

impl Dimension {
    fn combine(&mut self, other: &Self, sign: i32) -> Option<()> {
        if self.repr != other.repr {
            return None;
        }
        for (name, power) in &other.powers {
            let entry = self.powers.entry(name.clone()).or_default();
            *entry = entry.checked_add(power.checked_mul(sign)?)?;
        }
        self.powers.retain(|_, p| *p != 0);
        Some(())
    }
}

pub fn numeric(name: &str) -> Option<String> {
    let s = name.to_ascii_lowercase();
    match s.as_str() {
        "f32" | "f64" | "i8" | "i16" | "i32" | "i64" | "i128" | "u8" | "u16" | "u32" | "u64"
        | "u128" => Some(s),
        "int" => Some("i64".into()),
        _ => None,
    }
}

#[derive(Default)]
struct Checker<'a> {
    file: &'a str,
    dims: BTreeMap<String, Dimension>,
    scales: HashMap<String, Vec<Scale>>,
    fields: HashMap<(String, String), String>,
    signatures: HashMap<String, Signature>,
    anonymous: Vec<UnitDecl>,
}

fn named(ty: Option<&TypeExpr>) -> String {
    if let Some(TypeExpr::Named { path, .. }) = ty {
        return path.join("::");
    }
    String::new()
}

fn imported_units<'a>(
    program: &'a Program,
    apis: &'a HashMap<String, ModuleApi>,
) -> impl Iterator<
    Item = (
        &'a str,
        &'a UnitApi,
        Option<&'a [ImportedSymbol]>,
        bool,
        Span,
    ),
> {
    let imports = program
        .imports
        .iter()
        .map(|imp| (&imp.path, imp.local_name(), None, imp.span))
        .chain(program.from_imports.iter().map(move |imp| {
            (
                &imp.path,
                program.symbol_module(imp),
                Some(&imp.symbols),
                imp.span,
            )
        }));
    imports.filter_map(|(path, module, symbols, span)| {
        let api = apis
            .get(module)
            .or_else(|| apis.get(&path.segments.join("__")))
            .or_else(|| apis.get(path.last_segment()))
            .or_else(|| apis.get(&path.display_str()))?;
        let full_package = symbols.is_none() && path.segments.len() > 1 && path.is_bare();
        Some((
            module,
            &api.units,
            symbols.map(Vec::as_slice),
            full_package,
            span,
        ))
    })
}

fn visible_unit_name(
    module: &str,
    symbols: Option<&[ImportedSymbol]>,
    full_package: bool,
    name: &str,
) -> String {
    if full_package {
        return name.to_owned();
    }
    if let Some(sym) = symbols.and_then(|syms| syms.iter().find(|s| s.name == name)) {
        sym.local_name().to_owned()
    } else {
        format!("{module}::{name}")
    }
}

pub(crate) fn visible_units(
    program: &Program,
    apis: &HashMap<String, ModuleApi>,
) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    for item in &program.items {
        if let Item::Unit(u) = item {
            names.insert(u.name.clone());
        }
    }
    for (module, api, symbols, full, _) in imported_units(program, apis) {
        for name in api.declared.keys() {
            names.insert(visible_unit_name(module, symbols, full, name));
            if full {
                names.insert(format!("{module}::{name}"));
            }
        }
    }
    names
}

pub(crate) fn lower(
    program: &mut Program,
    apis: &HashMap<String, ModuleApi>,
    file: &str,
) -> Result<ModuleApi> {
    let _timing = crate::timings::span("type-analysis");
    let mut c = Checker {
        file,
        ..Checker::default()
    };
    for (module, imported, symbols, full_package, span) in imported_units(program, apis) {
        let visible_name = |name: &str| visible_unit_name(module, symbols, full_package, name);
        for (name, (dim, scales)) in &imported.declared {
            if full_package {
                let key = format!("{module}::{name}");
                c.dims.insert(key.clone(), dim.clone());
                c.scales.insert(key, scales.clone());
            }
            let key = visible_name(name);
            if let Some(prev) = c.dims.insert(key.clone(), dim.clone())
                && prev != *dim
            {
                return Err(c.error(span, "Doppelter Einheitentyp"));
            }
            c.scales.insert(key, scales.clone());
        }
        let qualify = |ty: &String| {
            if imported.declared.contains_key(ty) {
                visible_name(ty)
            } else {
                ty.clone()
            }
        };
        for (name, (params, ret)) in &imported.functions {
            c.signatures.insert(
                visible_name(name),
                (params.iter().map(qualify).collect(), qualify(ret)),
            );
        }
    }
    c.resolve(
        program
            .items
            .iter()
            .filter_map(|i| {
                if let Item::Unit(u) = i {
                    Some(u.clone())
                } else {
                    None
                }
            })
            .collect(),
    )?;
    for item in &program.items {
        match item {
            Item::TypeAll(s) => {
                for field in &s.fields {
                    c.fields
                        .insert((s.name.clone(), field.name.clone()), named(Some(&field.ty)));
                }
            }
            Item::Fn(f) => c.signature(f),
            _ => {}
        }
    }
    let mut exports = UnitApi::default();
    for imp in program.from_imports.iter().filter(|i| i.exported) {
        for sym in &imp.symbols {
            let name = sym.local_name();
            if let (Some(dim), Some(scales)) = (c.dims.get(name), c.scales.get(name)) {
                exports
                    .declared
                    .insert(name.to_owned(), (dim.clone(), scales.clone()));
            }
            if let Some(sig) = c.signatures.get(name) {
                exports.functions.insert(name.to_owned(), sig.clone());
            }
        }
    }
    for item in &mut program.items {
        match item {
            Item::Unit(u) => {
                let dim = &c.dims[&u.name];
                u.repr = dim.repr.clone();
                exports
                    .declared
                    .insert(u.name.clone(), (dim.clone(), u.scales.clone()));
            }
            Item::Fn(f) => {
                if f.receiver.is_none() {
                    exports
                        .functions
                        .insert(f.name.clone(), c.signatures[&f.name].clone());
                }
                c.function(f)?;
            }
            _ => {}
        }
    }
    program
        .items
        .extend(c.anonymous.into_iter().map(Item::Unit));
    let mut api = ModuleApi::from_program(program);
    api.units = exports;
    Ok(api)
}

impl Checker<'_> {
    fn error(&self, span: Span, msg: impl Into<String>) -> PhosError {
        PhosError::new(self.file, span, msg)
    }

    fn resolve(&mut self, mut pending: Vec<UnitDecl>) -> Result<()> {
        while !pending.is_empty() {
            let Some(i) = pending.iter().position(|u| {
                numeric(&u.factors[0].0).is_some()
                    || u.factors.iter().all(|(n, _)| self.dims.contains_key(n))
            }) else {
                return Err(self.error(pending[0].span, "Unbekannte oder zyklische Dimension."));
            };
            let u = pending.remove(i);
            let first = &u.factors[0].0;
            let dim = if let Some(repr) = numeric(first) {
                if u.factors.len() != 1 {
                    return Err(self.error(
                        u.span,
                        "Zahlentyp darf keine weiteren Dimensionsfaktoren haben.",
                    ));
                }
                Dimension {
                    repr,
                    powers: BTreeMap::from([(format!("{}::{}", self.file, u.name), 1)]),
                }
            } else {
                let mut d = self.dims[first].clone();
                for (n, sign) in &u.factors[1..] {
                    d.combine(&self.dims[n], *sign).ok_or_else(|| {
                        self.error(u.span, "Inkompatible Zahlentypen oder zu große Dimension.")
                    })?;
                }
                d
            };
            if self.dims.insert(u.name.clone(), dim).is_some() {
                return Err(self.error(u.span, "Doppelter Einheitentyp."));
            }
            self.scales.insert(u.name, u.scales);
        }
        Ok(())
    }

    fn signature(&mut self, f: &FnDecl) {
        self.signatures.insert(
            f.name.clone(),
            (
                f.params
                    .iter()
                    .filter(|p| !p.is_self)
                    .map(|p| named(p.ty.as_ref()))
                    .collect(),
                named(f.ret.as_ref().map(|r| &r.ty)),
            ),
        );
    }

    fn function(&mut self, f: &mut FnDecl) -> Result<()> {
        let mut vars = Scope::new();
        for p in &mut f.params {
            let ty = if p.is_self {
                f.receiver
                    .as_ref()
                    .map(|path| path.join("::"))
                    .unwrap_or_default()
            } else {
                named(p.ty.as_ref())
            };
            if self.dims.contains_key(&ty) && p.attach.is_none() {
                p.attach = Some(AttachKind::Copy)
            }
            vars.insert(p.name.clone(), ty);
        }
        self.block(&mut f.body, vars, &named(f.ret.as_ref().map(|r| &r.ty)))
    }

    fn block(&mut self, body: &mut [Stmt], mut vars: Scope, ret: &str) -> Result<()> {
        self.block_in_scope(body, &mut vars, ret)
    }

    fn block_in_scope(&mut self, body: &mut [Stmt], vars: &mut Scope, ret: &str) -> Result<()> {
        for stmt in body {
            match stmt {
                Stmt::Bind {
                    name, ty, value, ..
                } => {
                    let t = self.expr(value, vars, &named(ty.as_ref()))?;
                    vars.insert(name.clone(), t);
                }
                Stmt::Assign {
                    target, ty, value, ..
                } => {
                    let expected = if ty.is_some() {
                        named(ty.as_ref())
                    } else {
                        self.expr(target, vars, "")?
                    };
                    let t = self.expr(value, vars, &expected)?;
                    if let Expr::Ident(n, _) = target {
                        vars.insert(n.clone(), t);
                    }
                }
                Stmt::CompoundAssign {
                    target, op, value, ..
                } => {
                    let t = self.expr(target, vars, "")?;
                    let additive = matches!(op, CompoundOp::Add | CompoundOp::Sub);
                    let v = self.expr(value, vars, if additive { &t } else { "" })?;
                    if self.dims.contains_key(&t) {
                        if !additive && self.dims.contains_key(&v) {
                            return Err(self.error(value.span(), "Zuweisung ändert die Dimension."));
                        }
                        raw(target);
                        if additive {
                            raw(value)
                        } else {
                            scalar(value, &self.dims[&t].repr)
                        }
                    }
                }
                Stmt::Return { value: Some(v), .. } => {
                    self.expr(v, vars, ret)?;
                }
                Stmt::Expr { expr, .. } | Stmt::Drop { expr, .. } => {
                    self.expr(expr, vars, "")?;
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
                    for (cond, b) in branches {
                        self.expr(cond, vars, "")?;
                        self.block(b, vars.clone(), ret)?;
                    }
                    if let Some(b) = else_body {
                        self.block(b, vars.clone(), ret)?
                    }
                }
                Stmt::While { cond, body, .. } => {
                    self.expr(cond, vars, "")?;
                    self.block(body, vars.clone(), ret)?;
                }
                Stmt::For {
                    iter,
                    body,
                    var,
                    second,
                    ..
                } => {
                    self.expr(iter, vars, "")?;
                    let mut local = vars.clone();
                    local.remove(var);
                    if let Some(n) = second {
                        local.remove(n);
                    }
                    self.block(body, local, ret)?;
                }
                Stmt::Start { tasks, .. } | Stmt::Wait { tasks, .. } => {
                    self.block_in_scope(tasks, vars, ret)?;
                }
                Stmt::With { body, .. } => self.block(body, vars.clone(), ret)?,
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    self.arms(scrutinee.as_mut(), arms, vars, ret, "")?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn value_block(
        &mut self,
        body: &mut [Stmt],
        mut vars: Scope,
        expected: &str,
    ) -> Result<String> {
        let Some((last, rest)) = body.split_last_mut() else {
            return Ok(expected.to_owned());
        };
        self.block_in_scope(rest, &mut vars, "")?;
        match last {
            Stmt::Expr { expr, .. } => self.expr(expr, &vars, expected),
            other => {
                self.block_in_scope(std::slice::from_mut(other), &mut vars, "")?;
                Ok(expected.to_owned())
            }
        }
    }

    fn arms(
        &mut self,
        s: Option<&mut Expr>,
        arms: &mut [MatchArm],
        vars: &Scope,
        ret: &str,
        expected: &str,
    ) -> Result<String> {
        if let Some(e) = s {
            self.expr(e, vars, "")?;
        }
        let mut t = expected.to_owned();
        for a in arms {
            if let Pattern::Condition(e) = &mut a.pattern {
                self.expr(e, vars, "")?;
            }
            match &mut a.body {
                MatchBody::Expr(e) => t = self.expr(e, vars, &t)?,
                MatchBody::Block(b) => self.block(b, vars.clone(), ret)?,
            }
        }
        Ok(t)
    }

    fn scale(&self, name: &str, scale: &str, s: Span) -> Result<&Scale> {
        self.scales
            .get(name)
            .and_then(|list| list.iter().find(|x| x.name == scale))
            .ok_or_else(|| self.error(s, format!("Unbekannte Skala `{name}.{scale}`.")))
    }

    fn result_type(&mut self, d: Dimension, s: Span) -> String {
        if d.powers.is_empty() {
            return d.repr;
        }
        if let Some((n, _)) = self.dims.iter().find(|(_, v)| **v == d) {
            return n.clone();
        }
        let name = format!("__PhosDimension{}", self.anonymous.len());
        self.anonymous.push(UnitDecl {
            name: name.clone(),
            span: s,
            repr: d.repr.clone(),
            scales: vec![],
            factors: vec![],
        });
        self.dims.insert(name.clone(), d);
        name
    }
    fn expr(&mut self, e: &mut Expr, vars: &Scope, expected: &str) -> Result<String> {
        let s = e.span();
        let mut ty = match e {
            Expr::Quantity {
                number,
                unit,
                scale,
                ..
            } => {
                let name = unit.as_deref().unwrap_or(expected).to_owned();
                if name.is_empty() {
                    return Err(
                        self.error(s, "Einheiten-Kurzform benötigt einen bekannten Zieltyp.")
                    );
                }
                let factor = self.scale(&name, scale, s)?;
                let value = crate::unit_scale::literal(number, factor, &self.dims[&name].repr)
                    .map_err(|msg| self.error(s, msg))?;
                *e = Expr::UnitWrap(name.clone(), Box::new(Expr::UnitNumber(value, s)), s);
                name
            }
            Expr::Ident(n, _) => vars.get(n).cloned().unwrap_or_default(),
            Expr::Field { object, field, .. } => {
                let owner = self.expr(object, vars, "")?;
                self.fields
                    .get(&(owner, field.clone()))
                    .cloned()
                    .unwrap_or_default()
            }
            Expr::Unary { expr, .. } => {
                let t = self.expr(expr, vars, expected)?;
                if self.dims.contains_key(&t) {
                    raw(expr);
                    wrap(e, &t);
                }
                t
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                let product = matches!(op, BinaryOp::Mul | BinaryOp::Div | BinaryOp::FloorDiv);
                let hint = if matches!(op, BinaryOp::Add | BinaryOp::Sub)
                    && self.dims.contains_key(expected)
                {
                    expected
                } else {
                    ""
                };
                let l = self.expr(left, vars, hint)?;
                let r = self.expr(
                    right,
                    vars,
                    if !product && self.dims.contains_key(&l) {
                        &l
                    } else {
                        hint
                    },
                )?;
                let ld = self.dims.get(&l).cloned();
                let rd = self.dims.get(&r).cloned();
                if ld.is_none() && rd.is_none() {
                    String::new()
                } else if product {
                    let mut d = ld.clone().unwrap_or_else(|| Dimension {
                        repr: rd.as_ref().unwrap().repr.clone(),
                        powers: Powers::new(),
                    });
                    if *op == BinaryOp::FloorDiv && (d.repr.starts_with('f') || rd.is_some()) {
                        return Err(self.error(s,"Ganzzahldivision einer Einheit erwartet einen ganzzahligen Basiswert und Skalar."));
                    }
                    if let Some(other) = &rd {
                        d.combine(other, if *op == BinaryOp::Mul { 1 } else { -1 })
                            .ok_or_else(|| {
                                self.error(s, "Inkompatible Basistypen der Dimensionen.")
                            })?;
                    }
                    if ld.is_some() {
                        raw(left)
                    } else {
                        scalar(left, &d.repr)
                    }
                    if rd.is_some() {
                        raw(right)
                    } else {
                        scalar(right, &d.repr)
                    }
                    let t = self.result_type(d, s);
                    if self.dims.contains_key(&t) {
                        wrap(e, &t)
                    }
                    t
                } else {
                    if ld != rd {
                        return Err(
                            self.error(s, format!("Inkompatible Dimensionen `{l}` und `{r}`."))
                        );
                    }
                    raw(left);
                    raw(right);
                    match op {
                        BinaryOp::Add | BinaryOp::Sub => {
                            wrap(e, &l);
                            l
                        }
                        BinaryOp::Eq
                        | BinaryOp::Ne
                        | BinaryOp::Lt
                        | BinaryOp::Le
                        | BinaryOp::Gt
                        | BinaryOp::Ge => "bool".into(),
                        _ => {
                            return Err(
                                self.error(s, "Operator für Dimensionen nicht unterstützt.")
                            );
                        }
                    }
                }
            }
            Expr::Call { callee, args, .. } => {
                let name = match callee.as_mut() {
                    Expr::Ident(n, _) => n.clone(),
                    Expr::ModuleAccess { module, member, .. } => format!("{module}::{member}"),
                    Expr::Field { object, field, .. } => {
                        let source = self.expr(object, vars, "")?;
                        if field == "to" && self.dims.contains_key(&source) {
                            let [
                                CallArg {
                                    value:
                                        Expr::Field {
                                            object: target,
                                            field: scale,
                                            ..
                                        },
                                    ..
                                },
                            ] = args.as_slice()
                            else {
                                return Err(self.error(s, ".to erwartet Typ.Skala."));
                            };
                            let dest = match target.as_ref() {
                                Expr::Ident(dest, _) => dest.clone(),
                                Expr::ModuleAccess { module, member, .. } => {
                                    format!("{module}::{member}")
                                }
                                _ => return Err(self.error(s, ".to erwartet Typ.Skala.")),
                            };
                            if self.dims.contains_key(expected) {
                                return Err(self.error(s,format!(".to liefert einen Skalar, erwartet wurde Dimension {expected}.")));
                            }
                            if self.dims.get(&dest) != self.dims.get(&source) {
                                return Err(self.error(
                                    s,
                                    format!("Falsche Dimension bei .to von {source} nach {dest}."),
                                ));
                            }
                            let factor = self.scale(&dest, scale, s)?;
                            let x = std::mem::replace(object, Box::new(Expr::Bool(false, s)));
                            let repr = &self.dims[&source].repr;
                            if factor.num == factor.den && !repr.starts_with('f') {
                                *e = Expr::UnitRaw(x, s);
                                return Ok(repr.clone());
                            }
                            *e = Expr::Convert(x, factor.num, factor.den, s);
                            return Ok("f64".into());
                        }
                        field.clone()
                    }
                    _ => {
                        self.expr(callee, vars, "")?;
                        String::new()
                    }
                };
                if self.dims.contains_key(&name) {
                    return Err(
                        self.error(s, "Einheiten mit Zahlenliteral und Skala konstruieren.")
                    );
                }
                let (params, ret) = self.signatures.get(&name).cloned().unwrap_or_default();
                for (idx, arg) in args.iter_mut().enumerate() {
                    let hint = if let Some(field) = &arg.name {
                        self.fields.get(&(name.clone(), field.clone()))
                    } else {
                        params.get(idx)
                    }
                    .cloned()
                    .unwrap_or_default();
                    self.expr(&mut arg.value, vars, &hint)?;
                }
                if self.fields.keys().any(|(n, _)| n == &name) {
                    name
                } else {
                    ret
                }
            }
            Expr::Try { expr, .. } | Expr::Attach { expr, .. } => {
                self.expr(expr, vars, expected)?
            }
            Expr::Map(pairs, _) => {
                for (k, v) in pairs {
                    self.expr(k, vars, "")?;
                    self.expr(v, vars, "")?;
                }
                String::new()
            }
            Expr::Object { head, body, .. } => {
                let t = self.expr(head, vars, "")?;
                self.block(body, vars.clone(), "")?;
                t
            }
            Expr::OrMatch { expr, arms, .. } => self.arms(Some(expr), arms, vars, "", expected)?,
            Expr::Cast(inner, ty) => {
                self.expr(inner, vars, "")?;
                ty.clone()
            }
            Expr::Format(xs, _) | Expr::List(xs, _) | Expr::ForeignBlock { inputs: xs, .. } => {
                for x in xs {
                    self.expr(x, vars, "")?;
                }
                String::new()
            }
            Expr::Index { object, index, .. }
            | Expr::Range {
                start: object,
                end: index,
                ..
            } => {
                self.expr(object, vars, "")?;
                self.expr(index, vars, "")?;
                String::new()
            }
            Expr::OrElse { expr, fallback, .. } => {
                self.expr(expr, vars, "")?;
                self.expr(fallback, vars, expected)?
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.arms(scrutinee.as_deref_mut(), arms, vars, "", expected)?,
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                let mut t = expected.to_owned();
                for (cond, body) in branches {
                    self.expr(cond, vars, "")?;
                    t = self.value_block(body, vars.clone(), &t)?;
                }
                self.value_block(else_body, vars.clone(), &t)?
            }
            Expr::Int(..) => "int".into(),
            Expr::Float(..) => "f64".into(),
            _ => String::new(),
        };
        if !expected.is_empty() {
            if let Some(d) = self.dims.get(expected) {
                if self.dims.get(&ty) != Some(d) {
                    return Err(self.error(
                        s,
                        format!("Falsche Dimension: erwartet `{expected}`, erhalten `{ty}`."),
                    ));
                }
                if ty != expected {
                    raw(e);
                    wrap(e, expected);
                }
            } else if numeric(expected).is_some() && self.dims.contains_key(&ty) {
                return Err(self.error(s, format!("Dimension {ty} statt Skalar {expected}.")));
            }
            ty = expected.to_owned();
        }
        Ok(ty)
    }
}

fn take(e: &mut Expr) -> Box<Expr> {
    let s = e.span();
    Box::new(std::mem::replace(e, Expr::Bool(false, s)))
}
fn raw(e: &mut Expr) {
    let s = e.span();
    *e = Expr::UnitRaw(take(e), s);
}
fn wrap(e: &mut Expr, name: &str) {
    let s = e.span();
    *e = Expr::UnitWrap(name.into(), take(e), s);
}
fn scalar(e: &mut Expr, repr: &str) {
    if repr.starts_with('f')
        && let Expr::Int(n, s) = e
    {
        *e = Expr::UnitNumber(format!("{n}.0{repr}"), *s);
    }
}

impl UnitApi {
    pub(crate) fn declared_names(&self) -> impl Iterator<Item = &String> {
        self.declared.keys()
    }
}
