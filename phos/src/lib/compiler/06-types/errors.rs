use crate::mutation::collect_mutated_roots;
use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::codegen::ModuleApi;
use crate::span::{PhosError, Span};

/// Target of a `!= None` / `== None` smart-cast (local variable/param or field path like `profile.nickname`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SmartCastTarget {
    pub root: String,
    pub fields: Vec<String>,
}

impl SmartCastTarget {
    pub fn from_expr(expr: &Expr) -> Option<Self> {
        match expr {
            Expr::Ident(name, _) => {
                if name == "None" || name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                    return None;
                }
                Some(Self {
                    root: name.clone(),
                    fields: Vec::new(),
                })
            }
            Expr::Field { object, field, .. } => {
                let mut base = Self::from_expr(object)?;
                base.fields.push(field.clone());
                Some(base)
            }
            _ => None,
        }
    }

    pub fn display(&self) -> String {
        if self.fields.is_empty() {
            self.root.clone()
        } else {
            format!("{}.{}", self.root, self.fields.join("."))
        }
    }
}

/// Resolved direct or transitive `from OtherErr` conversion edge for an `enum` / `type ... one:`.
#[derive(Debug, Clone)]
pub struct FromEdge {
    pub target_ty: TypeExpr,
    pub target_key: String,
    /// Immediate variant name on the outer enum (e.g. `IoErr` or `NetErr`).
    pub direct_variant: String,
    /// Direct child Rust type path if transitive (e.g. `Some("NetErr")` for `AppErr -> NetErr -> IoErr`), `None` if direct.
    pub via_direct_ty: Option<TypeExpr>,
    pub span: Span,
}

pub fn is_result_type(ty: &TypeExpr) -> Option<(&TypeExpr, &TypeExpr)> {
    if let TypeExpr::Named { path, args, .. } = ty
        && path.len() == 1
        && path[0] == "Result"
        && args.len() == 2
    {
        return Some((&args[0], &args[1]));
    }
    None
}

pub fn is_optional_type(ty: &TypeExpr) -> Option<&TypeExpr> {
    match ty {
        TypeExpr::Optional { inner, .. } => Some(inner.as_ref()),
        TypeExpr::Named { path, args, .. }
            if path.len() == 1 && path[0] == "Option" && args.len() == 1 =>
        {
            Some(&args[0])
        }
        _ => None,
    }
}

pub fn is_none_type(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { path, args, .. } if path.len() == 1 && path[0] == "None" && args.is_empty())
}

pub fn is_nested_result(ty: &TypeExpr) -> bool {
    is_result_type(ty).is_some_and(|(ok_ty, _)| is_result_type(ok_ty).is_some())
}

pub fn is_nested_optional(ty: &TypeExpr) -> bool {
    is_optional_type(ty).is_some_and(|inner| is_optional_type(inner).is_some())
}

pub fn is_explicit_ok(expr: &Expr) -> bool {
    matches!(expr, Expr::Call { callee, .. } if matches!(callee.as_ref(), Expr::Ident(n, _) if n == "Ok"))
}

pub fn is_explicit_err(expr: &Expr) -> bool {
    matches!(expr, Expr::Call { callee, .. } if matches!(callee.as_ref(), Expr::Ident(n, _) if n == "Err"))
}

pub fn is_explicit_some(expr: &Expr) -> bool {
    matches!(expr, Expr::Call { callee, .. } if matches!(callee.as_ref(), Expr::Ident(n, _) if n == "Some"))
}

pub fn is_none_literal(expr: &Expr) -> bool {
    matches!(expr, Expr::Ident(n, _) if n == "None")
}

pub fn format_type_phos(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Optional { inner, .. } => format!("{}?", format_type_phos(inner)),
        TypeExpr::FnType { params, ret, .. } => {
            let ps: Vec<String> = params.iter().map(format_type_phos).collect();
            match ret {
                Some(r) => format!("fn({}) -> {}", ps.join(", "), format_type_phos(r)),
                None => format!("fn({})", ps.join(", ")),
            }
        }
        TypeExpr::Named { path, args, .. } => {
            let base = if path.len() == 1 {
                path[0].clone()
            } else {
                path.join(":")
            };
            if args.is_empty() {
                base
            } else {
                let a: Vec<String> = args.iter().map(format_type_phos).collect();
                format!("{base}[{}]", a.join(", "))
            }
        }
    }
}

pub fn type_key(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named { path, args, .. } if args.is_empty() => path.join(":"),
        _ => format_type_phos(ty),
    }
}

pub fn from_variant_name(ty: &TypeExpr, used: &HashSet<String>) -> String {
    let base = match ty {
        TypeExpr::Named { path, .. } if !path.is_empty() => {
            let last = path.last().unwrap();
            if !used.contains(last) {
                return last.clone();
            }
            path.join("_")
        }
        _ => format_type_phos(ty),
    };
    if !used.contains(&base) {
        return base;
    }
    let mut idx = 2usize;
    loop {
        let cand = format!("{base}_{idx}");
        if !used.contains(&cand) {
            return cand;
        }
        idx += 1;
    }
}

/// Resolves all direct and transitive `from OtherErr` edges for `enum_decl`,
/// rejecting duplicates, cycles, and `from`-diamonds with clear Phos compile errors.
pub fn resolve_enum_from_edges(
    enum_decl: &TypeOneDecl,
    program: &Program,
    external_apis: &HashMap<String, ModuleApi>,
    file: &str,
) -> Result<Vec<FromEdge>, PhosError> {
    if enum_decl.from_errors.is_empty() {
        return Ok(Vec::new());
    }

    // Build lookup of direct `from` declarations across local enums + external modules.
    let mut local_froms: HashMap<String, Vec<TypeExpr>> = HashMap::new();
    for item in &program.items {
        if let Item::TypeOne(e) = item {
            local_froms.insert(
                e.name.clone(),
                e.from_errors.iter().map(|f| f.ty.clone()).collect(),
            );
        }
    }

    let lookup_froms = |key: &str| -> Vec<TypeExpr> {
        if let Some(v) = local_froms.get(key) {
            return v.clone();
        }
        if let Some((mod_name, enum_name)) = key.split_once(':')
            && let Some(api) = external_apis.get(mod_name)
            && let Some(v) = api.enum_from_errors.get(enum_name)
        {
            return v
                .iter()
                .map(|t| qualify_type_in_module(t, mod_name))
                .collect();
        }
        Vec::new()
    };

    let mut used_variant_names: HashSet<String> =
        enum_decl.variants.iter().map(|v| v.name.clone()).collect();

    // Map target_key -> first discovered path (for diamond detection).
    let mut reached_via: HashMap<String, Vec<String>> = HashMap::new();
    let mut edges: Vec<FromEdge> = Vec::new();

    for fe in &enum_decl.from_errors {
        let child_key = type_key(&fe.ty);
        if child_key == enum_decl.name {
            return Err(PhosError::new(
                file,
                fe.span,
                format!(
                    "Zyklisches `from` in `{}`: Fehlertyp kann nicht sich selbst einbinden.",
                    enum_decl.name
                ),
            ));
        }

        let variant_name = from_variant_name(&fe.ty, &used_variant_names);
        used_variant_names.insert(variant_name.clone());

        let direct_path = vec![enum_decl.name.clone(), child_key.clone()];
        if let Some(prev_path) = reached_via.get(&child_key) {
            return Err(PhosError::new(
                file,
                fe.span,
                format!(
                    "Fehler-Diamant in `{}`: `{child_key}` wird über zwei Wege eingebunden ({} und {}).",
                    enum_decl.name,
                    prev_path.join(" -> "),
                    direct_path.join(" -> ")
                ),
            )
            .with_hint(
                "Entferne den doppelten `from`-Pfad, sodass jeder Fehlertyp über genau einen Weg eingebunden ist.",
            ));
        }
        reached_via.insert(child_key.clone(), direct_path.clone());
        edges.push(FromEdge {
            target_ty: fe.ty.clone(),
            target_key: child_key.clone(),
            direct_variant: variant_name.clone(),
            via_direct_ty: None,
            span: fe.span,
        });

        // Traverse transitive `from` edges from `child_key`.
        let mut stack: Vec<(String, Vec<String>)> = vec![(child_key.clone(), direct_path)];
        while let Some((curr_key, path)) = stack.pop() {
            for next_ty in lookup_froms(&curr_key) {
                let next_key = type_key(&next_ty);
                if next_key == enum_decl.name || path.contains(&next_key) {
                    return Err(PhosError::new(
                        file,
                        fe.span,
                        format!(
                            "Zyklisches `from` in `{}`: Zyklus über `{} -> {next_key}`.",
                            enum_decl.name,
                            path.join(" -> ")
                        ),
                    ));
                }
                let mut next_path = path.clone();
                next_path.push(next_key.clone());
                if let Some(prev_path) = reached_via.get(&next_key) {
                    return Err(PhosError::new(
                        file,
                        fe.span,
                        format!(
                            "Fehler-Diamant in `{}`: `{next_key}` wird über zwei Wege eingebunden ({} und {}).",
                            enum_decl.name,
                            prev_path.join(" -> "),
                            next_path.join(" -> ")
                        ),
                    )
                    .with_hint(
                        "Entferne den doppelten `from`-Pfad, sodass jeder Fehlertyp über genau einen Weg eingebunden ist.",
                    ));
                }
                reached_via.insert(next_key.clone(), next_path.clone());
                edges.push(FromEdge {
                    target_ty: next_ty,
                    target_key: next_key.clone(),
                    direct_variant: variant_name.clone(),
                    via_direct_ty: Some(fe.ty.clone()),
                    span: fe.span,
                });
                stack.push((next_key, next_path));
            }
        }
    }

    Ok(edges)
}

fn qualify_type_in_module(ty: &TypeExpr, mod_name: &str) -> TypeExpr {
    match ty {
        TypeExpr::Named { path, args, span } => {
            let new_path = if path.len() == 1
                && !crate::types_check::is_builtin_copy_type_name(&path[0])
                && !matches!(
                    path[0].as_str(),
                    "Str"
                        | "str"
                        | "Map"
                        | "map"
                        | "List"
                        | "list"
                        | "Result"
                        | "Option"
                        | "AnyErr"
                ) {
                vec![mod_name.to_string(), path[0].clone()]
            } else {
                path.clone()
            };
            let new_args = args
                .iter()
                .map(|a| qualify_type_in_module(a, mod_name))
                .collect();
            TypeExpr::Named {
                path: new_path,
                args: new_args,
                span: *span,
            }
        }
        TypeExpr::Optional { inner, span } => TypeExpr::Optional {
            inner: Box::new(qualify_type_in_module(inner, mod_name)),
            span: *span,
        },
        TypeExpr::FnType { params, ret, span } => TypeExpr::FnType {
            params: params
                .iter()
                .map(|p| qualify_type_in_module(p, mod_name))
                .collect(),
            ret: ret
                .as_ref()
                .map(|r| Box::new(qualify_type_in_module(r, mod_name))),
            span: *span,
        },
    }
}

/// Extracts all `target != None` (or `None != target`) smart-cast targets from a condition.
pub fn extract_not_none_targets(cond: &Expr) -> Vec<SmartCastTarget> {
    let mut out = Vec::new();
    collect_not_none_targets(cond, &mut out);
    out
}

fn collect_not_none_targets(cond: &Expr, out: &mut Vec<SmartCastTarget>) {
    match cond {
        Expr::Binary {
            op: BinaryOp::And,
            left,
            right,
            ..
        } => {
            collect_not_none_targets(left, out);
            collect_not_none_targets(right, out);
        }
        Expr::Binary {
            op: BinaryOp::Ne,
            left,
            right,
            ..
        } => {
            if is_none_literal(right)
                && let Some(t) = SmartCastTarget::from_expr(left)
                && !out.contains(&t)
            {
                out.push(t);
            } else if is_none_literal(left)
                && let Some(t) = SmartCastTarget::from_expr(right)
                && !out.contains(&t)
            {
                out.push(t);
            }
        }
        _ => {}
    }
}

/// Extracts `target == None` (or `None == target`) smart-cast targets from a condition.
pub fn extract_is_none_targets(cond: &Expr) -> Vec<SmartCastTarget> {
    let mut out = Vec::new();
    if let Expr::Binary {
        op: BinaryOp::Eq,
        left,
        right,
        ..
    } = cond
    {
        if is_none_literal(right)
            && let Some(t) = SmartCastTarget::from_expr(left)
        {
            out.push(t);
        } else if is_none_literal(left)
            && let Some(t) = SmartCastTarget::from_expr(right)
        {
            out.push(t);
        }
    }
    out
}

/// Returns `true` if `stmts` unconditionally returns from the enclosing function on all paths.
pub fn always_returns(stmts: &[Stmt]) -> bool {
    for stmt in stmts {
        match stmt {
            Stmt::Return { .. } => return true,
            Stmt::If {
                branches,
                else_body: Some(eb),
                ..
            } => {
                if branches.iter().all(|(_, b)| always_returns(b)) && always_returns(eb) {
                    return true;
                }
            }
            Stmt::Match { arms, .. }
                if !arms.is_empty()
                    && arms.iter().all(|a| match &a.body {
                        MatchBody::Block(b) => always_returns(b),
                        MatchBody::Expr(_) => false,
                    }) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Returns `true` if `stmts` unconditionally exits the current block (via `return`, `break`, or `continue`).
pub fn always_exits(stmts: &[Stmt]) -> bool {
    for stmt in stmts {
        match stmt {
            Stmt::Return { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => return true,
            Stmt::If {
                branches,
                else_body: Some(eb),
                ..
            } => {
                if branches.iter().all(|(_, b)| always_exits(b)) && always_exits(eb) {
                    return true;
                }
            }
            Stmt::Match { arms, .. }
                if !arms.is_empty()
                    && arms.iter().all(|a| match &a.body {
                        MatchBody::Block(b) => always_exits(b),
                        MatchBody::Expr(_) => false,
                    }) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

#[derive(Debug, Clone)]
struct SmartCastState {
    inner_ty: TypeExpr,
    mutated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OuterReturnKind {
    None,
    Plain,
    Result,
    Optional,
}

/// Validates all Chapter 03 & 04 rules for a parsed Phos program.
pub fn validate_program(
    program: &Program,
    file: &str,
    external_apis: &HashMap<String, ModuleApi>,
) -> Result<(), PhosError> {
    let _timing = crate::timings::span("type-analysis");
    // 1. Validate all `from`-error graphs (no duplicates, cycles, or diamonds).
    for item in &program.items {
        if let Item::TypeOne(e) = item {
            let _ = resolve_enum_from_edges(e, program, external_apis, file)?;
        }
    }

    let local_api = ModuleApi::from_program_with_deps(
        program,
        external_apis,
        &Default::default(),
        &HashMap::new(),
    );
    let mut v = Validator {
        file,
        local_api: &local_api,
        external_apis,
        var_scopes: Vec::new(),
        smart_casts: Vec::new(),
        current_ret: None,
        current_outer_kind: OuterReturnKind::None,
    };

    for item in &program.items {
        if let Item::Fn(f) = item {
            v.validate_fn(
                f,
                f.receiver
                    .as_ref()
                    .and_then(|path| path.last())
                    .map(String::as_str),
            )?;
        }
    }

    Ok(())
}

struct Validator<'a> {
    file: &'a str,
    local_api: &'a ModuleApi,
    external_apis: &'a HashMap<String, ModuleApi>,
    var_scopes: Vec<HashMap<String, TypeExpr>>,
    smart_casts: Vec<HashMap<SmartCastTarget, SmartCastState>>,
    current_ret: Option<TypeExpr>,
    current_outer_kind: OuterReturnKind,
}

impl<'a> Validator<'a> {
    fn push_scope(&mut self) {
        self.var_scopes.push(HashMap::new());
        self.smart_casts.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.var_scopes.pop();
        self.smart_casts.pop();
    }

    fn declare_var(&mut self, name: &str, ty: Option<TypeExpr>) {
        if let Some(t) = ty
            && let Some(scope) = self.var_scopes.last_mut()
        {
            scope.insert(name.to_string(), t);
        }
    }

    fn lookup_var(&self, name: &str) -> Option<TypeExpr> {
        for scope in self.var_scopes.iter().rev() {
            if let Some(t) = scope.get(name) {
                return Some(t.clone());
            }
        }
        None
    }

    fn lookup_smart_cast(&self, target: &SmartCastTarget) -> Option<&SmartCastState> {
        for frame in self.smart_casts.iter().rev() {
            if let Some(st) = frame.get(target) {
                return Some(st);
            }
        }
        None
    }

    fn add_smart_cast(&mut self, target: SmartCastTarget, inner_ty: TypeExpr) {
        if let Some(frame) = self.smart_casts.last_mut() {
            frame.insert(
                target,
                SmartCastState {
                    inner_ty,
                    mutated: false,
                },
            );
        }
    }

    fn invalidate_root(&mut self, root: &str) {
        for frame in self.smart_casts.iter_mut() {
            for (target, state) in frame.iter_mut() {
                if target.root == root {
                    state.mutated = true;
                }
            }
        }
    }

    fn lookup_struct_field(&self, struct_ty: &TypeExpr, field: &str) -> Option<TypeExpr> {
        let TypeExpr::Named { path, .. } = struct_ty else {
            return None;
        };
        if path.len() == 1 {
            if let Some(fields) = self.local_api.struct_fields.get(&path[0]) {
                return fields.get(field).cloned();
            }
        } else if path.len() == 2
            && let Some(api) = self.external_apis.get(&path[0])
            && let Some(fields) = api.struct_fields.get(&path[1])
        {
            return fields
                .get(field)
                .map(|t| qualify_type_in_module(t, &path[0]));
        }
        None
    }

    fn lookup_target_raw_type(&self, target: &SmartCastTarget) -> Option<TypeExpr> {
        let mut curr = self.lookup_var(&target.root)?;
        for f in &target.fields {
            curr = self.lookup_struct_field(&curr, f)?;
        }
        Some(curr)
    }

    fn is_mutating_method(&self, method_name: &str) -> bool {
        if self
            .local_api
            .method_sigs
            .get(method_name)
            .is_some_and(|sig| matches!(sig.self_mode, SelfMode::Mut | SelfMode::Take))
        {
            return true;
        }
        self.external_apis.values().any(|api| {
            api.method_sigs
                .get(method_name)
                .is_some_and(|sig| matches!(sig.self_mode, SelfMode::Mut | SelfMode::Take))
        })
    }

    fn infer_if_tail_type(&self, expr: &Expr, narrowed: &[SmartCastTarget]) -> Option<TypeExpr> {
        if let Some(target) = SmartCastTarget::from_expr(expr)
            && narrowed.contains(&target)
            && let Some(raw_ty) = self.lookup_target_raw_type(&target)
            && let Some(inner) = is_optional_type(&raw_ty)
        {
            return Some(inner.clone());
        }
        self.infer_expr_type(expr)
    }

    fn infer_expr_type(&self, expr: &Expr) -> Option<TypeExpr> {
        if let Some(target) = SmartCastTarget::from_expr(expr)
            && let Some(st) = self.lookup_smart_cast(&target)
            && !st.mutated
        {
            return Some(st.inner_ty.clone());
        }
        self.infer_expr_type_raw(expr)
    }

    fn infer_expr_type_raw(&self, expr: &Expr) -> Option<TypeExpr> {
        match expr {
            Expr::Int(_, s) => Some(named("int", *s)),
            Expr::WideNumber(literal, s) => literal.ty(*s),
            Expr::Float(_, s) => Some(named("f64", *s)),
            Expr::Str(_, s) | Expr::Format(_, s) => Some(named("str", *s)),
            Expr::Cast(e, ty) => Some(named(ty, e.span())),
            Expr::UnitWrap(ty, _, s)
            | Expr::Quantity {
                unit: Some(ty),
                span: s,
                ..
            } => Some(named(ty, *s)),
            Expr::Convert(_, _, _, s) => Some(named("f64", *s)),
            Expr::Map(pairs, s) => {
                let (k, v) = pairs.first()?;
                Some(TypeExpr::Named {
                    path: vec!["Map".into()],
                    args: vec![self.infer_expr_type(k)?, self.infer_expr_type(v)?],
                    span: *s,
                })
            }
            Expr::Embed(..)
            | Expr::Quantity { unit: None, .. }
            | Expr::UnitRaw(..)
            | Expr::UnitNumber(..) => None,
            Expr::Object { head, .. } => self.infer_expr_type(head),
            Expr::Bool(_, s) => Some(named("bool", *s)),
            Expr::Ident(n, s) => {
                if n == "None" {
                    return Some(named("None", *s));
                }
                self.lookup_var(n)
            }
            Expr::List(items, s) => {
                let elem = items
                    .first()
                    .and_then(|i| self.infer_expr_type(i))
                    .unwrap_or_else(|| named("int", *s));
                Some(TypeExpr::Named {
                    path: vec!["List".to_string()],
                    args: vec![elem],
                    span: *s,
                })
            }
            Expr::Field { object, field, .. } => {
                if let Expr::Ident(name, s) = object.as_ref()
                    && self.local_api.enums.contains(name)
                {
                    return Some(named(name, *s));
                }
                let obj_ty = self.infer_expr_type(object)?;
                self.lookup_struct_field(&obj_ty, field)
            }
            Expr::ModuleAccess {
                module,
                member,
                span,
            } => {
                if let Some(api) = self.external_apis.get(module)
                    && api.enums.contains(member)
                {
                    return Some(TypeExpr::Named {
                        path: vec![module.clone(), member.clone()],
                        args: Vec::new(),
                        span: *span,
                    });
                }
                None
            }
            Expr::Call { callee, args, span } => {
                if let Expr::Ident(name, _) = callee.as_ref() {
                    if crate::types_check::is_builtin_copy_type_name(name) {
                        return Some(named(name, *span));
                    }
                    if name == "len" {
                        return Some(named("int", *span));
                    }
                    if name == "Some" && args.len() == 1 {
                        let inner = self.infer_expr_type(&args[0].value)?;
                        return Some(TypeExpr::Optional {
                            inner: Box::new(inner),
                            span: *span,
                        });
                    }
                    if self.local_api.structs.contains(name) {
                        return Some(named(name, *span));
                    }
                    if let Some(ret) = self.local_api.fn_returns.get(name) {
                        return ret.as_ref().map(|r| r.ty.clone());
                    }
                }
                if let Some((mod_name, item_name)) = callee.module_member()
                    && let Some(api) = self.external_apis.get(mod_name)
                {
                    if api.structs.contains(item_name) {
                        return Some(TypeExpr::Named {
                            path: vec![mod_name.to_string(), item_name.to_string()],
                            args: Vec::new(),
                            span: *span,
                        });
                    }
                    if let Some(ret) = api.fn_returns.get(item_name) {
                        return ret
                            .as_ref()
                            .map(|r| qualify_type_in_module(&r.ty, mod_name));
                    }
                }
                if let Expr::Field { object, field, .. } = callee.as_ref() {
                    if let Expr::Ident(enum_name, s) = object.as_ref()
                        && self.local_api.enums.contains(enum_name)
                    {
                        return Some(named(enum_name, *s));
                    }
                    if let Some(obj_ty) = self.infer_expr_type(object)
                        && let TypeExpr::Named { path, .. } = &obj_ty
                        && let Some(type_name) = path.last()
                        && let Some(ret) = self
                            .local_api
                            .typed_methods
                            .get(&(type_name.clone(), field.clone()))
                    {
                        return ret.ret.as_ref().map(|r| r.ty.clone());
                    }
                    if let Some(sig) = self.local_api.method_sigs.get(field) {
                        return sig.ret.as_ref().map(|r| r.ty.clone());
                    }
                    for (mname, api) in self.external_apis {
                        if let Some(sig) = api.method_sigs.get(field) {
                            return sig
                                .ret
                                .as_ref()
                                .map(|r| qualify_type_in_module(&r.ty, mname));
                        }
                    }
                }
                None
            }
            Expr::ForeignBlock { ret, .. } => ret.clone(),
            Expr::Try { expr, .. } => {
                let inner_ty = self.infer_expr_type(expr)?;
                if let Some((ok_ty, _)) = is_result_type(&inner_ty) {
                    return Some(ok_ty.clone());
                }
                if let Some(opt_inner) = is_optional_type(&inner_ty) {
                    return Some(opt_inner.clone());
                }
                None
            }
            Expr::OrElse { expr, fallback, .. } => {
                if let Some(t) = self.infer_expr_type(expr) {
                    if let Some((ok_ty, _)) = is_result_type(&t) {
                        return Some(ok_ty.clone());
                    }
                    if let Some(opt_inner) = is_optional_type(&t) {
                        return Some(opt_inner.clone());
                    }
                }
                self.infer_expr_type(fallback)
            }
            Expr::OrMatch { expr, arms, .. } => {
                if let Some(t) = self.infer_expr_type(expr)
                    && let Some((ok_ty, _)) = is_result_type(&t)
                {
                    return Some(ok_ty.clone());
                }
                for arm in arms {
                    if let MatchBody::Expr(e) = &arm.body
                        && let Some(t) = self.infer_expr_type(e)
                    {
                        return Some(t);
                    }
                }
                None
            }
            Expr::Attach {
                kind: AttachKind::Pub,
                span,
                ..
            } => Some(TypeExpr::Named {
                path: vec!["None".into()],
                args: vec![],
                span: *span,
            }),
            Expr::Attach { expr, .. } => self.infer_expr_type(expr),
            Expr::Match { arms, .. } => {
                for arm in arms {
                    if let MatchBody::Expr(e) = &arm.body
                        && let Some(t) = self.infer_expr_type(e)
                    {
                        return Some(t);
                    }
                }
                None
            }
            Expr::If {
                branches,
                else_body,
                span,
            } => {
                let mut saw_none = false;
                let mut found: Option<TypeExpr> = None;
                let mut negated_none: Vec<SmartCastTarget> = Vec::new();
                for (cond, body) in branches {
                    let mut active = negated_none.clone();
                    active.extend(extract_not_none_targets(cond));
                    if let Some(Stmt::Expr { expr, .. }) = body.last() {
                        if is_none_literal(expr) {
                            saw_none = true;
                        } else if let Some(t) = self.infer_if_tail_type(expr, &active)
                            && found.is_none()
                        {
                            found = Some(t);
                        }
                    }
                    negated_none.extend(extract_is_none_targets(cond));
                }
                if let Some(Stmt::Expr { expr, .. }) = else_body.last() {
                    if is_none_literal(expr) {
                        saw_none = true;
                    } else if let Some(t) = self.infer_if_tail_type(expr, &negated_none)
                        && found.is_none()
                    {
                        found = Some(t);
                    }
                }
                match (found, saw_none) {
                    (Some(t), true) if is_optional_type(&t).is_none() => Some(TypeExpr::Optional {
                        inner: Box::new(t),
                        span: *span,
                    }),
                    (Some(t), _) => Some(t),
                    _ => None,
                }
            }
            Expr::Unary { op, expr, span } => match op {
                UnaryOp::Not => Some(named("bool", *span)),
                UnaryOp::Neg => self.infer_expr_type(expr),
            },
            Expr::Binary { op, left, span, .. } => match op {
                BinaryOp::Eq
                | BinaryOp::Ne
                | BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge
                | BinaryOp::In
                | BinaryOp::NotIn
                | BinaryOp::And
                | BinaryOp::Or => Some(named("bool", *span)),
                _ => self.infer_expr_type(left),
            },
            Expr::Index { object, .. } => {
                if let Some(TypeExpr::Named { path, args, .. }) = self.infer_expr_type(object)
                    && path.len() == 1
                    && (path[0] == "List" || path[0] == "list")
                    && args.len() == 1
                {
                    return Some(args[0].clone());
                }
                None
            }
            Expr::Range { .. } => None,
        }
    }

    fn validate_fn(&mut self, f: &FnDecl, receiver: Option<&str>) -> Result<(), PhosError> {
        self.push_scope();
        for p in &f.params {
            if p.is_self {
                if let Some(recv) = receiver {
                    self.declare_var("self", Some(named(recv, p.span)));
                }
            } else {
                self.declare_var(&p.name, p.ty.clone());
            }
        }

        let prev_ret = self.current_ret.take();
        let prev_outer = self.current_outer_kind;

        self.current_ret = f.ret.as_ref().map(|r| r.ty.clone());
        self.current_outer_kind = match &f.ret {
            None => OuterReturnKind::None,
            Some(r) if is_none_type(&r.ty) => OuterReturnKind::None,
            Some(r) if r.attach.is_none() && is_result_type(&r.ty).is_some() => {
                OuterReturnKind::Result
            }
            Some(r) if r.attach.is_none() && is_optional_type(&r.ty).is_some() => {
                OuterReturnKind::Optional
            }
            Some(_) => OuterReturnKind::Plain,
        };

        // Explicit `return` check for every function with `-> ...`
        if let Some(ret) = &f.ret
            && !is_none_type(&ret.ty)
            && !always_returns(&f.body)
        {
            let err = if is_result_type(&ret.ty).is_some_and(|(ok_ty, _)| is_none_type(ok_ty)) {
                PhosError::new(
                    self.file,
                    f.span,
                    format!(
                        "Funktion `{}` mit Rückgabetyp `{}` muss explizit mit `return None` enden.",
                        f.name,
                        format_type_phos(&ret.ty)
                    ),
                )
                .with_hint("Füge am Funktionsende `return None` hinzu (kein stilles `Ok(())`).")
            } else if let Some((ok, err)) = is_result_type(&ret.ty) {
                PhosError::new(
                    self.file,
                    f.span,
                    format!(
                        "Nicht alle Pfade in `{}` liefern einen Wert oder einen Fehler.",
                        f.name
                    ),
                )
                .with_hint(format!(
                    "Nutze bei `-> {} || {}` auf jedem Pfad `return` oder `fail`.",
                    format_type_phos(ok),
                    format_type_phos(err)
                ))
            } else {
                PhosError::new(
                    self.file,
                    f.span,
                    format!(
                        "Funktion `{}` gibt `{}` zurück, aber nicht alle Pfade enden mit `return`.",
                        f.name,
                        format_type_phos(&ret.ty)
                    ),
                )
                .with_hint("Jede Funktion mit `-> ...` benötigt ein explizites `return`.")
            };
            self.current_ret = prev_ret;
            self.current_outer_kind = prev_outer;
            self.pop_scope();
            return Err(err);
        }

        let res = self.validate_stmts(&f.body);

        self.current_ret = prev_ret;
        self.current_outer_kind = prev_outer;
        self.pop_scope();
        res
    }

    fn validate_stmts(&mut self, stmts: &[Stmt]) -> Result<(), PhosError> {
        for stmt in stmts {
            self.validate_stmt(stmt)?;
        }
        Ok(())
    }

    fn validate_stmt(&mut self, stmt: &Stmt) -> Result<(), PhosError> {
        match stmt {
            Stmt::With { name, body, .. } => {
                self.invalidate_root(name);
                crate::object_blocks::visit_entries(body, &mut |e| self.validate_expr(e))
            }
            Stmt::Extern { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => Ok(()),
            Stmt::Bind {
                name, ty, value, ..
            } => {
                self.validate_expr(value)?;
                let inferred = ty.clone().or_else(|| self.infer_expr_type(value));
                self.declare_var(name, inferred);
                Ok(())
            }
            Stmt::Assign {
                target, ty, value, ..
            } => {
                // Validate RHS reads first (before invalidating LHS target!).
                self.validate_expr(value)?;
                let inferred = ty.clone().or_else(|| self.infer_expr_type(value));
                if let Expr::Ident(name, _) = target {
                    if self.lookup_var(name).is_none() {
                        self.declare_var(name, inferred);
                    } else {
                        self.invalidate_root(name);
                    }
                } else if let Some(sc_target) = SmartCastTarget::from_expr(target) {
                    self.invalidate_root(&sc_target.root);
                } else {
                    self.validate_expr(target)?;
                }
                Ok(())
            }
            Stmt::CompoundAssign { target, value, .. } => {
                self.validate_expr(value)?;
                if let Some(sc_target) = SmartCastTarget::from_expr(target) {
                    self.invalidate_root(&sc_target.root);
                } else {
                    self.validate_expr(target)?;
                }
                Ok(())
            }
            Stmt::Return { value, span, .. } => {
                match (self.current_outer_kind, value) {
                    (OuterReturnKind::None, Some(_v)) => {
                        return Err(PhosError::new(
                            self.file,
                            *span,
                            "Funktion ohne Rückgabetyp (`->`) darf keinen Wert mit `return` zurückgeben.",
                        ));
                    }
                    (OuterReturnKind::None, None) => return Ok(()),
                    (_, None) => {
                        return Err(PhosError::new(
                            self.file,
                            *span,
                            "`return` ohne Wert in einer Funktion mit Rückgabetyp.",
                        )
                        .with_hint("Gib einen Wert zurück oder `return None` bei `Result[None, ...]` / `T?`."));
                    }
                    (_, Some(v)) => {
                        self.validate_expr(v)?;
                        self.validate_return_value(v, *span)?;
                    }
                }
                Ok(())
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
                let mut negated_none_targets = Vec::new();
                for (cond, body) in branches {
                    self.push_scope();
                    for t in &negated_none_targets {
                        if let Some(raw_ty) = self.lookup_target_raw_type(t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t.clone(), inner.clone());
                        }
                    }
                    self.validate_expr(cond)?;
                    for t in extract_not_none_targets(cond) {
                        if let Some(raw_ty) = self.lookup_target_raw_type(&t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t, inner.clone());
                        }
                    }
                    self.validate_stmts(body)?;
                    self.pop_scope();
                    negated_none_targets.extend(extract_is_none_targets(cond));
                }

                if let Some(eb) = else_body {
                    self.push_scope();
                    for t in &negated_none_targets {
                        if let Some(raw_ty) = self.lookup_target_raw_type(t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t.clone(), inner.clone());
                        }
                    }
                    self.validate_stmts(eb)?;
                    self.pop_scope();
                }

                // Early-exit guard: `if x == None: return/break/continue ...`
                if else_body.is_none()
                    && !branches.is_empty()
                    && branches.iter().all(|(_, b)| always_exits(b))
                {
                    for t in negated_none_targets {
                        if let Some(raw_ty) = self.lookup_target_raw_type(&t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t, inner.clone());
                        }
                    }
                }
                Ok(())
            }
            Stmt::While { cond, body, .. } => {
                self.validate_expr(cond)?;
                // Loops repeat: pre-invalidate any root mutated anywhere in the loop body before checking reads.
                let mutated_roots =
                    collect_mutated_roots(body, &|_, field| self.is_mutating_method(field));
                for root in &mutated_roots {
                    self.invalidate_root(root);
                }
                self.push_scope();
                self.validate_stmts(body)?;
                self.pop_scope();
                Ok(())
            }
            Stmt::For {
                var,
                second,
                iter,
                body,
                ..
            } => {
                self.validate_expr(iter)?;
                let mutated_roots =
                    collect_mutated_roots(body, &|_, field| self.is_mutating_method(field));
                for root in &mutated_roots {
                    self.invalidate_root(root);
                }
                let (first_ty, second_ty) =
                    iter.iteration_types(self.infer_expr_type(iter), second.is_some());
                self.push_scope();
                self.declare_var(var, first_ty);
                if let Some(second) = second {
                    self.declare_var(second, second_ty);
                }
                self.validate_stmts(body)?;
                self.pop_scope();
                Ok(())
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let scrut_ty = if let Some(e) = scrutinee.as_ref() {
                    self.validate_expr(e)?;
                    self.infer_expr_type(e)
                } else {
                    None
                };
                for arm in arms {
                    self.push_scope();
                    if let Pattern::Condition(cond) = &arm.pattern {
                        self.validate_expr(cond)?;
                    }
                    self.declare_pattern_bindings(&arm.pattern, scrut_ty.as_ref(), true);
                    match &arm.body {
                        MatchBody::Expr(e) => self.validate_expr(e)?,
                        MatchBody::Block(stmts) => self.validate_stmts(stmts)?,
                    }
                    self.pop_scope();
                }
                Ok(())
            }
            Stmt::Start { tasks, .. } | Stmt::Wait { tasks, .. } => {
                // Task groups consume Result values and propagate the first failure.
                for task in tasks {
                    match task {
                        Stmt::Expr { expr, .. } => self.validate_expr(expr)?,
                        _ => self.validate_stmt(task)?,
                    }
                }
                Ok(())
            }
            Stmt::Drop { expr, .. } => {
                self.validate_expr(expr)?;
                if let Some(t) = SmartCastTarget::from_expr(expr) {
                    self.invalidate_root(&t.root);
                }
                Ok(())
            }
            Stmt::Expr { expr, span } => {
                self.validate_expr(expr)?;
                self.validate_expr_stmt_discard(expr, *span)?;
                Ok(())
            }
        }
    }

    fn validate_return_value(&self, v: &Expr, span: Span) -> Result<(), PhosError> {
        let Some(ret_ty) = &self.current_ret else {
            return Ok(());
        };

        // `return Err(...)` forbidden outside `-> Result[...]`
        if is_explicit_err(v) && self.current_outer_kind != OuterReturnKind::Result {
            return Err(PhosError::new(
                self.file,
                span,
                "`return Err(...)` ist nur in Funktionen mit `Result[...]` als Rückgabetyp erlaubt.",
            )
            .with_hint("Ändere den Rückgabetyp auf `-> Result[Wert, Fehler]` oder behandle den Fehler hier."));
        }

        // Nested `Result[Result[...], E]` requires explicit `Ok(...)` or `Err(...)`
        if is_nested_result(ret_ty) && !is_explicit_ok(v) && !is_explicit_err(v) {
            return Err(PhosError::new(
                self.file,
                span,
                "Bei verschachteltem `Result[Result[...], ...]` muss `Ok(...)` oder `Err(...)` explizit angegeben werden.",
            ));
        }

        if self.current_outer_kind == OuterReturnKind::Result
            && matches!(v, Expr::Call { .. })
            && !is_explicit_ok(v)
            && !is_explicit_err(v)
            && let Some(actual) = self.infer_expr_type(v)
            && type_key(&actual) == type_key(ret_ty)
        {
            return Err(PhosError::new(self.file, span,
                "`return` erwartet den Erfolgswert. Der Aufruf liefert selbst ein Ergebnis mit Fehlerfall.")
                .with_hint("Mit `return aufruf()?` reichst du den Fehler weiter. Mit `||` kannst du ihn hier behandeln."));
        }

        // Nested `T??` requires explicit `Some(...)` or `None` (unless expr is already `T??`)
        if is_nested_optional(ret_ty)
            && !is_explicit_some(v)
            && !is_none_literal(v)
            && !self
                .infer_expr_type(v)
                .is_some_and(|t| is_nested_optional(&t))
        {
            return Err(PhosError::new(
                self.file,
                span,
                "Bei verschachteltem Optional (`T??`) muss `Some(...)` oder `None` explizit angegeben werden.",
            ));
        }

        // `Result[T??, E]` also requires explicit `Some(...)` / `None` for the nested optional
        if let Some((ok_ty, _)) = is_result_type(ret_ty)
            && is_nested_optional(ok_ty)
            && !is_explicit_ok(v)
            && !is_explicit_err(v)
            && !is_explicit_some(v)
            && !is_none_literal(v)
            && !self
                .infer_expr_type(v)
                .is_some_and(|t| is_nested_optional(&t))
        {
            return Err(PhosError::new(
                self.file,
                span,
                "Bei verschachteltem Optional (`T??`) in `Result` muss `Some(...)` oder `None` explizit angegeben werden.",
            ));
        }

        Ok(())
    }

    fn validate_expr_stmt_discard(&self, expr: &Expr, span: Span) -> Result<(), PhosError> {
        match expr {
            // Explicitly handled via `|| wert` (including `|| None`) or `|| match err:`
            Expr::OrElse { .. } | Expr::OrMatch { .. } => Ok(()),
            // Bare `expr?` as a statement is ONLY allowed when success type is `None`!
            Expr::Try { expr: inner, .. } => {
                if let Some(inner_ty) = self.infer_expr_type(inner) {
                    if let Some((ok_ty, _)) = is_result_type(&inner_ty) {
                        if !is_none_type(ok_ty) {
                            return Err(PhosError::new(
                                self.file,
                                span,
                                format!(
                                    "Ein nacktes `expr?` als eigene Zeile ist nur erlaubt, wenn der Erfolgstyp `None` ist (hier: `{}`).",
                                    format_type_phos(ok_ty)
                                ),
                            )
                            .with_hint(
                                "Binde das Ergebnis mit `wert := ...?` oder ignoriere es bewusst mit `_ := ...?`.",
                            ));
                        }
                    } else if let Some(opt_inner) = is_optional_type(&inner_ty)
                        && !is_none_type(opt_inner)
                    {
                        return Err(PhosError::new(
                            self.file,
                            span,
                            format!(
                                "Ein nacktes `expr?` auf `{}` verwirft den ausgepackten Wert.",
                                format_type_phos(&inner_ty)
                            ),
                        )
                        .with_hint("Binde das Ergebnis mit `wert := ...?`."));
                    }
                }
                Ok(())
            }
            // Bare expression returning `Result[...]` must NEVER be silently discarded!
            other => {
                if let Some(ty) = self.infer_expr_type(other)
                    && is_result_type(&ty).is_some()
                {
                    return Err(PhosError::new(
                        self.file,
                        span,
                        format!(
                            "Ein `{}` darf nicht still weggeworfen werden.",
                            format_type_phos(&ty)
                        ),
                    )
                    .with_hint(
                        "Reiche den Fehler mit `?` weiter, behandle ihn mit `|| match err:`, oder ignoriere ihn bewusst mit `... || None` bzw. `_ := ...`.",
                    ));
                }
                Ok(())
            }
        }
    }

    fn validate_expr(&mut self, expr: &Expr) -> Result<(), PhosError> {
        // Check if this expression reads a smart-cast target that has been invalidated by mutation.
        if let Some(target) = SmartCastTarget::from_expr(expr)
            && let Some(st) = self.lookup_smart_cast(&target)
            && st.mutated
        {
            return Err(PhosError::new(
                self.file,
                expr.span(),
                format!(
                    "Smart-Cast für `{}` ungültig: `{}` wurde nach der `!= None`-Prüfung verändert.",
                    target.display(),
                    target.root
                ),
            )
            .with_hint(format!(
                "Binde den Wert vor der Änderung (`val := {}`) oder prüfe erneut mit `if {} != None:`.",
                target.display(),
                target.display()
            )));
        }

        match expr {
            Expr::Int(_, _)
            | Expr::WideNumber(..)
            | Expr::Float(_, _)
            | Expr::Str(_, _)
            | Expr::Bool(_, _)
            | Expr::Ident(_, _)
            | Expr::ModuleAccess { .. } => Ok(()),
            Expr::Quantity { .. } | Expr::UnitNumber(..) | Expr::Embed(..) => Ok(()),
            Expr::Cast(e, _)
            | Expr::UnitWrap(_, e, _)
            | Expr::UnitRaw(e, _)
            | Expr::Convert(e, ..) => self.validate_expr(e),
            Expr::Format(xs, _) => {
                for e in xs {
                    self.validate_expr(e)?;
                }
                Ok(())
            }
            Expr::Map(pairs, _) => {
                for (k, v) in pairs {
                    self.validate_expr(k)?;
                    self.validate_expr(v)?;
                }
                Ok(())
            }
            Expr::Object { head, body, .. } => {
                self.validate_expr(head)?;
                crate::object_blocks::visit_entries(body, &mut |e| self.validate_expr(e))
            }
            Expr::List(items, _) => {
                for it in items {
                    self.validate_expr(it)?;
                }
                Ok(())
            }
            Expr::Field { object, .. } => {
                // Only recurse into object if this field path itself wasn't already an active smart-cast target
                if SmartCastTarget::from_expr(expr)
                    .and_then(|t| self.lookup_smart_cast(&t))
                    .is_none()
                {
                    self.validate_expr(object)?;
                }
                Ok(())
            }
            Expr::Call { callee, args, .. } => {
                // Check for mutating method call `obj.mut_method(...)`
                let mutating_root = if let Expr::Field { object, field, .. } = callee.as_ref() {
                    if self.is_mutating_method(field) {
                        SmartCastTarget::from_expr(object).map(|t| t.root)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Expr::Field { object, .. } = callee.as_ref() {
                    // Only validate receiver read if it's not a pure mutating call invalidating itself
                    if mutating_root.is_none() {
                        self.validate_expr(object)?;
                    }
                } else {
                    self.validate_expr(callee)?;
                }
                for a in args {
                    self.validate_expr(&a.value)?;
                }
                if let Some(root) = mutating_root {
                    self.invalidate_root(&root);
                }
                Ok(())
            }
            Expr::Index { object, index, .. } => {
                self.validate_expr(object)?;
                self.validate_expr(index)
            }
            Expr::Range { start, end, .. } => {
                self.validate_expr(start)?;
                self.validate_expr(end)
            }
            Expr::Unary { expr, .. } => self.validate_expr(expr),
            Expr::Binary {
                op, left, right, ..
            } => {
                // A None comparison can establish a fresh cast of the original optional.
                if matches!(op, BinaryOp::Eq | BinaryOp::Ne) {
                    let optional = if is_none_literal(right) {
                        Some(left.as_ref())
                    } else if is_none_literal(left) {
                        Some(right.as_ref())
                    } else {
                        None
                    };
                    if let Some(target) = optional.and_then(SmartCastTarget::from_expr)
                        && self
                            .lookup_target_raw_type(&target)
                            .as_ref()
                            .and_then(is_optional_type)
                            .is_some()
                    {
                        return Ok(());
                    }
                }
                self.validate_expr(left)?;
                self.validate_expr(right)
            }
            Expr::OrElse { expr, fallback, .. } => {
                self.validate_expr(expr)?;
                self.validate_expr(fallback)
            }
            Expr::OrMatch {
                expr,
                err_name,
                arms,
                span,
            } => {
                self.validate_expr(expr)?;
                let err_ty = self
                    .infer_expr_type(expr)
                    .and_then(|t| is_result_type(&t).map(|(_, e)| e.clone()));
                if let Some(t) = self.infer_expr_type(expr)
                    && is_optional_type(&t).is_some()
                {
                    return Err(PhosError::new(
                        self.file,
                        *span,
                        "`|| match err:` ist für `Result[T, E]` gedacht, nicht für `T?`.",
                    )
                    .with_hint("Nutze bei `T?` stattdessen `|| wert`, `if wert != None:` oder normales `match`."));
                }
                for arm in arms {
                    self.push_scope();
                    if let Some(err_name) = err_name {
                        self.declare_var(err_name, err_ty.clone());
                    }
                    self.declare_pattern_bindings(&arm.pattern, err_ty.as_ref(), true);
                    match &arm.body {
                        MatchBody::Expr(e) => self.validate_expr(e)?,
                        MatchBody::Block(stmts) => self.validate_stmts(stmts)?,
                    }
                    self.pop_scope();
                }
                Ok(())
            }
            Expr::Try { expr: inner, span } => {
                self.validate_expr(inner)?;
                match self.current_outer_kind {
                    OuterReturnKind::None | OuterReturnKind::Plain => {
                        return Err(PhosError::new(
                            self.file,
                            *span,
                            "`?` ist in einer Funktion ohne `Result[...]` oder `T?` im Rückgabetyp nicht erlaubt.",
                        )
                        .with_hint("Behandle den Fehler hier mit `|| wert` oder `|| match err:` oder gib `Result[...]` / `T?` zurück."));
                    }
                    OuterReturnKind::Result => {
                        // Outer-wrapper rule: in `-> Result[T, E]` (including `Result[T?, E]`), `?` ONLY propagates `Err`, NOT `Option`!
                        if let Some(inner_ty) = self.infer_expr_type(inner)
                            && is_optional_type(&inner_ty).is_some()
                        {
                            return Err(PhosError::new(
                                self.file,
                                *span,
                                format!(
                                    "`?` reicht in einer `Result`-Funktion ausschließlich `Err` weiter — nicht `{}` (äußere-Hülle-Regel).",
                                    format_type_phos(&inner_ty)
                                ),
                            )
                            .with_hint("Prüfe den optionalen Wert mit `|| wert`, `if wert != None:` oder `match`."));
                        }
                    }
                    OuterReturnKind::Optional => {
                        // Outer-wrapper rule: in `-> T?`, `?` ONLY propagates `None`, NOT `Result`!
                        if let Some(inner_ty) = self.infer_expr_type(inner)
                            && is_result_type(&inner_ty).is_some()
                        {
                            return Err(PhosError::new(
                                self.file,
                                *span,
                                format!(
                                    "`?` auf `{}` ist in einer `T?`-Funktion nicht erlaubt (äußere Hülle ist `T?`, nicht `Result`).",
                                    format_type_phos(&inner_ty)
                                ),
                            )
                            .with_hint("Behandle das `Result` mit `|| wert` oder `|| match err:` oder ändere den Rückgabetyp auf `Result[...]`."));
                        }
                    }
                }
                Ok(())
            }
            Expr::Attach { expr, kind, .. } => {
                if matches!(
                    kind,
                    AttachKind::Mut | AttachKind::Take | AttachKind::Drop | AttachKind::Pub
                ) && let Some(t) = SmartCastTarget::from_expr(expr)
                {
                    // For `!take` / `!drop` on a smart-cast target itself, validate read first, then invalidate
                    if matches!(kind, AttachKind::Take | AttachKind::Drop | AttachKind::Pub) {
                        self.validate_expr(expr)?;
                    }
                    self.invalidate_root(&t.root);
                    return Ok(());
                }
                self.validate_expr(expr)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let scrut_ty = if let Some(e) = scrutinee.as_deref() {
                    self.validate_expr(e)?;
                    self.infer_expr_type(e)
                } else {
                    None
                };
                for arm in arms {
                    self.push_scope();
                    if let Pattern::Condition(cond) = &arm.pattern {
                        self.validate_expr(cond)?;
                    }
                    self.declare_pattern_bindings(&arm.pattern, scrut_ty.as_ref(), true);
                    match &arm.body {
                        MatchBody::Expr(e) => self.validate_expr(e)?,
                        MatchBody::Block(stmts) => self.validate_stmts(stmts)?,
                    }
                    self.pop_scope();
                }
                Ok(())
            }
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                let mut negated_none_targets = Vec::new();
                for (cond, body) in branches {
                    self.push_scope();
                    for t in &negated_none_targets {
                        if let Some(raw_ty) = self.lookup_target_raw_type(t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t.clone(), inner.clone());
                        }
                    }
                    self.validate_expr(cond)?;
                    for t in extract_not_none_targets(cond) {
                        if let Some(raw_ty) = self.lookup_target_raw_type(&t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t, inner.clone());
                        }
                    }
                    self.validate_stmts(body)?;
                    self.pop_scope();
                    negated_none_targets.extend(extract_is_none_targets(cond));
                }
                self.push_scope();
                for t in &negated_none_targets {
                    if let Some(raw_ty) = self.lookup_target_raw_type(t)
                        && let Some(inner) = is_optional_type(&raw_ty)
                    {
                        self.add_smart_cast(t.clone(), inner.clone());
                    }
                }
                self.validate_stmts(else_body)?;
                self.pop_scope();
                Ok(())
            }
            Expr::ForeignBlock { inputs, .. } => {
                for inp in inputs {
                    self.validate_expr(inp)?;
                }
                Ok(())
            }
        }
    }

    fn declare_pattern_bindings(
        &mut self,
        pat: &Pattern,
        scrut_ty: Option<&TypeExpr>,
        shorthand: bool,
    ) {
        match pat {
            Pattern::Ident(name, _) => {
                let bound_ty = scrut_ty.map(|t| {
                    if let Some(inner) = is_optional_type(t)
                        && shorthand
                        && !is_nested_optional(t)
                    {
                        inner.clone()
                    } else {
                        t.clone()
                    }
                });
                self.declare_var(name, bound_ty);
            }
            Pattern::Variant { path, bindings, .. } => {
                let variant_name = path.last().map(|s| s.as_str()).unwrap_or("");
                let field_tys: Vec<Option<TypeExpr>> = match (variant_name, scrut_ty) {
                    ("Some", Some(TypeExpr::Optional { inner, .. })) => {
                        vec![Some((**inner).clone())]
                    }
                    ("Ok", Some(TypeExpr::Named { path: tp, args, .. }))
                        if tp.len() == 1 && tp[0] == "Result" =>
                    {
                        vec![args.first().cloned()]
                    }
                    ("Err", Some(TypeExpr::Named { path: tp, args, .. }))
                        if tp.len() == 1 && tp[0] == "Result" =>
                    {
                        vec![args.get(1).cloned()]
                    }
                    (_, Some(TypeExpr::Named { path: tp, args, .. })) => {
                        let (found, generics) = if tp.len() == 1 {
                            (
                                self.local_api
                                    .enum_variants
                                    .get(&tp[0])
                                    .and_then(|vs| vs.get(variant_name)),
                                self.local_api.struct_generics.get(&tp[0]),
                            )
                        } else {
                            let api = self.external_apis.get(&tp[0]);
                            (
                                api.and_then(|a| a.enum_variants.get(&tp[1]))
                                    .and_then(|vs| vs.get(variant_name)),
                                api.and_then(|a| a.struct_generics.get(&tp[1])),
                            )
                        };
                        found
                            .map(|fs| {
                                fs.iter()
                                    .map(|ty| {
                                        Some(crate::ownership::substitute_type_args(
                                            ty,
                                            generics.map(|g| g.as_slice()).unwrap_or(&[]),
                                            args,
                                        ))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default()
                    }
                    _ => Vec::new(),
                };
                for (idx, b) in bindings.iter().enumerate() {
                    let fty = field_tys.get(idx).and_then(|t| t.as_ref());
                    self.declare_pattern_bindings(b, fty, false);
                }
            }
            _ => {}
        }
    }
}

fn named(name: &str, span: Span) -> TypeExpr {
    TypeExpr::Named {
        path: vec![name.to_string()],
        args: Vec::new(),
        span,
    }
}
