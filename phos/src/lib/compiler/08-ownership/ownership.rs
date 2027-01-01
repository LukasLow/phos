use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::checker::PhosWarning;
use crate::codegen::{MethodSig, ModuleApi, ParamPass, param_pass_mode};
use crate::copyability::{
    NonCopyCause, UNKNOWN_TYPE_SENTINEL, check_type_copyable, format_copy_diagnostic,
    generic_has_clone_bound, split_generic_param, substitute_type, unify_type_args,
};
use crate::requirements::Operator;
use crate::span::{PhosError, Span};

/// Returns `true` ONLY for built-in primitive types that copy automatically (02-ownership.md).
/// Custom structs/enums (even tiny ones like `Point`, `Vec3`, or `FileHandle(fd i64)`), `str`,
/// `List`, `Map`, `Result`, and Optionals NEVER auto-copy.
pub fn is_primitive_type_name(name: &str) -> bool {
    crate::types_check::is_builtin_copy_type_name(name)
}

/// Returns `true` iff `ty` copies automatically (only built-in primitives and function values).
pub fn is_primitive_copy_type(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Named { path, args, .. } if path.len() == 1 && args.is_empty() => {
            is_primitive_type_name(&path[0])
        }
        TypeExpr::FnType { .. } => true,
        _ => false,
    }
}

/// Returns `true` for Phos `GROSS` constant identifiers (e.g. `USER`, `LIMIT`, `MAX_SIZE`).
pub fn is_all_caps_const(name: &str) -> bool {
    name.chars().any(|c| c.is_ascii_uppercase()) && !name.chars().any(|c| c.is_ascii_lowercase())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VarAccess {
    Owned,
    BorrowRead,
    BorrowMut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchMode {
    Read,
    Mut,
    Take,
}

#[derive(Debug, Clone)]
struct MutMatchFrame {
    active_bindings: HashSet<String>,
    mutated: bool,
}

#[derive(Debug, Clone)]
struct VarInfo {
    ty: Option<TypeExpr>,
    access: VarAccess,
    is_const_gross: bool,
    is_self: bool,
    from_self: bool,
}

pub fn check_program(
    program: &Program,
    file: &str,
    external_apis: &HashMap<String, ModuleApi>,
) -> Result<Vec<PhosWarning>, PhosError> {
    let _timing = crate::timings::span("type-analysis");
    let dep_type_infos: HashMap<String, crate::types_check::ModuleTypeInfo> = external_apis
        .iter()
        .map(|(k, v)| (k.clone(), v.type_info.clone()))
        .collect();
    let own_api = ModuleApi::from_program_with_deps(
        program,
        external_apis,
        &Default::default(),
        &dep_type_infos,
    );
    let mut checker = OwnershipChecker {
        file,
        unit_types: crate::units::visible_units(program, external_apis),
        published_here: Default::default(),
        event_types: program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::TypeAll(t) if t.generics.is_empty() => Some(t.name.clone()),
                Item::TypeOne(t) if t.generics.is_empty() => Some(t.name.clone()),
                Item::TypeNewtype(t) => Some(t.name.clone()),
                _ => None,
            })
            .collect(),
        own_api,
        external_apis,
        drop_impls: HashSet::new(),
        scopes: Vec::new(),
        current_fn_name: String::new(),
        active_generics: HashMap::new(),
        arithmetic_generics: HashSet::new(),
        mut_match_frames: Vec::new(),
        warnings: Vec::new(),
        return_borrow: None,
    };
    checker.check(program)?;
    checker
        .warnings
        .sort_by_key(|w| (w.span.line, w.span.col_start));
    Ok(checker.warnings)
}

struct OwnershipChecker<'a> {
    file: &'a str,
    own_api: ModuleApi,
    unit_types: HashSet<String>,
    event_types: HashSet<String>,
    // Definite same-block publications; complex control flow is left to Rust's move checker.
    published_here: Vec<HashSet<String>>,
    external_apis: &'a HashMap<String, ModuleApi>,
    drop_impls: HashSet<String>,
    scopes: Vec<HashMap<String, VarInfo>>,
    current_fn_name: String,
    active_generics: HashMap<String, bool>,
    arithmetic_generics: HashSet<String>,
    mut_match_frames: Vec<MutMatchFrame>,
    warnings: Vec<PhosWarning>,
    return_borrow: Option<AttachKind>,
}

impl<'a> OwnershipChecker<'a> {
    fn copies(&self, ty: &TypeExpr) -> bool {
        if is_primitive_copy_type(ty) {
            return true;
        }
        let TypeExpr::Named { path, .. } = ty else {
            return false;
        };
        if self.unit_types.contains(&path.join("::")) {
            return true;
        }
        match path.as_slice() {
            [name] => self.own_api.copy_types.contains(name),
            [module, name] => ModuleApi::resolve_route(self.external_apis, module)
                .is_some_and(|api| api.copy_types.contains(name)),
            _ => false,
        }
    }

    fn err(&self, span: Span, msg: impl Into<String>) -> PhosError {
        PhosError::new(self.file, span, msg)
    }

    fn push_scope(&mut self) {
        // A nested control-flow scope can reinitialize a moved variable.
        // Forget definite facts at that boundary; rustc still validates moves.
        if let Some(published) = self.published_here.last_mut() {
            published.clear();
        }
        self.published_here.push(HashSet::new());
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.published_here.pop();
        self.scopes.pop();
    }

    fn declare(&mut self, name: &str, info: VarInfo) {
        if let Some(published) = self.published_here.last_mut() {
            published.remove(name);
        }
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string(), info);
        }
    }

    fn lookup(&self, name: &str) -> Option<&VarInfo> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn lookup_with_depth(&self, name: &str) -> Option<(usize, &VarInfo)> {
        self.scopes
            .iter()
            .enumerate()
            .rev()
            .find_map(|(depth, s)| s.get(name).map(|info| (depth, info)))
    }

    fn check(&mut self, program: &Program) -> Result<(), PhosError> {
        for methods in program.contracts.values() {
            for method in methods {
                self.check_return_signature(method)?;
            }
        }
        for item in &program.items {
            match item {
                Item::Alias(..) | Item::Unit(_) | Item::TypeNewtype(_) | Item::TypeAny(_) => {}
                Item::Const(c) => self.check_expr(&c.value)?,
                Item::TypeAll(s) => self.check_struct(s)?,
                Item::TypeOne(e) => self.check_enum(e)?,
                Item::Fn(f) => self.check_fn(f, f.receiver.as_deref())?,
            }
        }
        Ok(())
    }

    fn check_struct(&mut self, s: &TypeAllDecl) -> Result<(), PhosError> {
        for f in &s.fields {
            if let Some(attach) = f.attach {
                return Err(self
                    .err(
                        f.span,
                        format!(
                            "Struct-Feld `{}` in `{}` darf kein Attachment (`!{}`) enthalten — Felder besitzen ihre Werte immer selbst.",
                            f.name,
                            s.name,
                            attach_label(attach)
                        ),
                    )
                    .with_hint(format!(
                        "Entferne `!{}` am Feld `{}`; Phos kennt keine Lifetimes in Typen.",
                        attach_label(attach),
                        f.name
                    )));
            }
            if let Some(default) = &f.default {
                self.check_expr(default)?;
            }
        }
        Ok(())
    }

    fn check_enum(&mut self, e: &TypeOneDecl) -> Result<(), PhosError> {
        for v in &e.variants {
            for f in &v.fields {
                if let Some(attach) = f.attach {
                    return Err(self
                        .err(
                            f.span,
                            format!(
                                "Enum-Feld `{}` in `{}.{}` darf kein Attachment (`!{}`) enthalten — Felder besitzen ihre Werte immer selbst.",
                                f.name,
                                e.name,
                                v.name,
                                attach_label(attach)
                            ),
                        )
                        .with_hint(format!(
                            "Entferne `!{}` am Feld `{}`; Phos kennt keine Lifetimes in Typen.",
                            attach_label(attach),
                            f.name
                        )));
                }
            }
        }
        Ok(())
    }

    fn check_return_signature(&self, f: &FnDecl) -> Result<(), PhosError> {
        // 3. Validate return type attachment (`!read` / `!mut` ONLY on methods with `self`)
        let self_mode = f
            .params
            .first()
            .map(|p| p.self_mode())
            .unwrap_or(SelfMode::None);
        if let Some(ret) = &f.ret {
            match ret.attach {
                Some(AttachKind::Read) => {
                    if self_mode == SelfMode::None {
                        return Err(self
                            .err(
                                ret.span,
                                format!(
                                    "Geliehene Rückgabe (`!read`) ist nur bei Methoden mit `self` erlaubt, nicht bei der freien Funktion `{}`.",
                                    f.name
                                ),
                            )
                            .with_hint(
                                "Gib stattdessen einen eigenen Wert zurück (ohne `!read`, mit `!copy` im Body, falls der Typ kopierbar ist) oder mache die Funktion zu einer Methode mit `self` als Quelle.",
                            ));
                    }
                    if self_mode == SelfMode::Take {
                        return Err(self
                            .err(
                                ret.span,
                                format!(
                                    "Methode `{}` mit `self!take` verbraucht `self` und kann keine geliehene Rückgabe (`!read`) in `self` liefern.",
                                    f.name
                                ),
                            )
                            .with_hint(
                                "Nutze `self` (`self!read`) oder gib einen eigenen Wert ohne `!read` zurück.",
                            ));
                    }
                }
                Some(AttachKind::Mut) => {
                    if self_mode == SelfMode::None {
                        return Err(self
                            .err(
                                ret.span,
                                format!(
                                    "Veränderbare geliehene Rückgabe (`!mut`) ist nur bei Methoden mit `self!mut` erlaubt, nicht bei der freien Funktion `{}`.",
                                    f.name
                                ),
                            )
                            .with_hint(
                                "Gib einen eigenen Wert zurück, kopiere mit `!copy`, falls der Typ kopierbar ist, oder definiere eine Methode mit `self!mut` als Quelle.",
                            ));
                    }
                    if self_mode != SelfMode::Mut {
                        return Err(self
                            .err(
                                ret.span,
                                format!(
                                    "Rückgabetyp `!mut` in Methode `{}` erfordert `self!mut` in der Signatur.",
                                    f.name
                                ),
                            )
                            .with_hint("Ändere den Empfänger auf `self!mut`."));
                    }
                }
                Some(
                    a @ (AttachKind::Copy | AttachKind::Drop | AttachKind::Sub | AttachKind::Pub),
                ) => {
                    return Err(self
                        .err(
                            ret.span,
                            format!(
                                "Ungültiges Rückgabe-Attachment `!{}` in `{}`.",
                                attach_label(a),
                                f.name
                            ),
                        )
                        .with_hint(
                            "Erlaubt im Rückgabetyp sind kein Attachment (`!take`), `!read` und `!mut`.",
                        ));
                }
                None | Some(AttachKind::Take) => {}
            }
        }

        Ok(())
    }

    fn check_fn(&mut self, f: &FnDecl, owner_path: Option<&[String]>) -> Result<(), PhosError> {
        let owner_type = owner_path.and_then(|path| path.last()).map(String::as_str);
        // Events are initially nominal non-generic types declared in this module.
        // Parameter passes use BorrowRead unchanged; a subscriber cannot take,
        // mutate or let the published value escape as an owned resource.
        for p in &f.params {
            if p.attach == Some(AttachKind::Sub) {
                let allowed = f.receiver.is_none()
                    && f.foreign.is_none()
                    && f.generics.is_empty()
                    && f.ret.is_none()
                    && f.params.len() == 1
                    && !p.is_self
                    && matches!(&p.ty, Some(TypeExpr::Named { path, args, .. })
                        if args.is_empty() && path.len() == 1
                        && self.event_types.contains(&path[0]));
                if !allowed {
                    return Err(self.err(
                        p.span,
                        "`!sub` erwartet einen lokalen, nicht-generischen eigenen Ereignistyp.",
                    ));
                }
            }
        }
        // 1. Validate parameter & `self` attachments
        for (idx, p) in f.params.iter().enumerate() {
            if p.is_self {
                if owner_type.is_none() {
                    return Err(self.err(
                        p.span,
                        format!(
                            "`self` ist nur in Methoden auf einem Typ erlaubt, nicht in der freien Funktion `{}`.",
                            f.name
                        ),
                    ));
                }
                if idx != 0 {
                    return Err(self.err(
                        p.span,
                        "`self` muss der erste Parameter einer Methode sein.",
                    ));
                }
                if let Some(a @ (AttachKind::Copy | AttachKind::Drop)) = p.attach {
                    return Err(self
                        .err(
                            p.span,
                            format!(
                                "Ungültiges Attachment `!{}` an `self` in `{}`.",
                                attach_label(a),
                                f.name
                            ),
                        )
                        .with_hint(
                            "Erlaubt für `self` sind nur `self` (`self!read`), `self!mut` und `self!take`.",
                        ));
                }
            } else if let Some(a @ (AttachKind::Copy | AttachKind::Drop)) = p.attach {
                // Unit lowering marks parameters it passes by value with Copy.
                if a == AttachKind::Copy
                    && let Some(TypeExpr::Named { path, .. }) = &p.ty
                    && self.unit_types.contains(&path.join("::"))
                {
                    continue;
                }
                return Err(self
                    .err(
                        p.span,
                        format!(
                            "Ungültiges Parameter-Attachment `!{}` bei `{}` in `{}`.",
                            attach_label(a),
                            p.name,
                            f.name
                        ),
                    )
                    .with_hint(
                        "Erlaubt für Parameter sind nur `!read` (Default), `!mut` und `!take`.",
                    ));
            }
        }

        // 2. Validate `__before_free__` lifecycle hook
        if f.name == "__before_free__" {
            let Some(ty_name) = owner_type else {
                return Err(self
                    .err(
                        f.span,
                        "`__before_free__` muss eine Methode auf einem Typ sein.",
                    )
                    .with_hint("Schreibe `def Typ.__before_free__(self!mut):`."));
            };
            let valid_self = f.params.len() == 1
                && f.params[0].is_self
                && f.params[0].attach == Some(AttachKind::Mut);
            if !valid_self {
                return Err(self
                    .err(
                        f.span,
                        format!(
                            "`__before_free__` auf `{ty_name}` muss genau einen Parameter `self!mut` haben."
                        ),
                    )
                    .with_hint(format!(
                        "Schreibe `def {ty_name}.__before_free__(self!mut):` (in Phos gibt es keine Ausnahmen für `self`)."
                    )));
            }
            if let Some(ret) = &f.ret {
                return Err(self
                    .err(
                        ret.span,
                        "`__before_free__` darf keinen Rückgabewert haben.",
                    )
                    .with_hint(format!(
                        "Für explizites Schließen mit Fehlerbehandlung nutze `def {ty_name}.close(self!take) -> Result[None, Err]:`."
                    )));
            }
            if !self.drop_impls.insert(ty_name.to_string()) {
                return Err(self.err(
                    f.span,
                    format!("Doppelte Definition von `__before_free__` für Typ `{ty_name}`."),
                ));
            }
        }

        self.check_return_signature(f)?;
        self.return_borrow = f.ret.as_ref().and_then(|r| r.attach);

        // 4. Check body statements with lexical ownership tracking
        let prev_fn = std::mem::replace(&mut self.current_fn_name, f.name.clone());
        let mut active_generics = HashMap::new();
        let mut arithmetic_generics = HashSet::new();
        let owner_generics = owner_path
            .map(|path| self.lookup_type_generics(path))
            .unwrap_or_default();
        for g in &owner_generics {
            let (name, _) = split_generic_param(g);
            active_generics.insert(name.to_string(), generic_has_clone_bound(g));
        }
        for g in &f.generics {
            let (name, _) = split_generic_param(g);
            active_generics.insert(name.to_string(), generic_has_clone_bound(g));
        }
        if owner_path.is_none()
            && let Some(needs) = self.own_api.requirements.get(&f.name)
        {
            for need in needs {
                match need.operator {
                    Some(Operator::Clone) => {
                        active_generics.insert(need.generic.clone(), true);
                    }
                    Some(Operator::Arithmetic | Operator::Integer) => {
                        arithmetic_generics.insert(need.generic.clone());
                    }
                    _ => {}
                }
            }
        }
        let prev_generics = std::mem::replace(&mut self.active_generics, active_generics);
        let prev_arith = std::mem::replace(&mut self.arithmetic_generics, arithmetic_generics);
        self.push_scope();

        for p in &f.params {
            if p.is_self {
                let ty = owner_path.map(|path| {
                    let args = owner_generics
                        .iter()
                        .map(|g| named_ty(split_generic_param(g).0, p.span))
                        .collect();
                    TypeExpr::Named {
                        path: path.to_vec(),
                        args,
                        span: p.span,
                    }
                });
                let access = match p.self_mode() {
                    SelfMode::Mut => VarAccess::BorrowMut,
                    SelfMode::Take => VarAccess::Owned,
                    SelfMode::Read | SelfMode::None => VarAccess::BorrowRead,
                };
                self.declare(
                    "self",
                    VarInfo {
                        ty,
                        access,
                        is_const_gross: false,
                        is_self: true,
                        from_self: access != VarAccess::Owned,
                    },
                );
            } else {
                let access =
                    if p.attach.is_none() && p.ty.as_ref().is_some_and(|ty| self.copies(ty)) {
                        VarAccess::Owned
                    } else {
                        match param_pass_mode(p) {
                            ParamPass::Value | ParamPass::OwnedMove => VarAccess::Owned,
                            ParamPass::BorrowRead => VarAccess::BorrowRead,
                            ParamPass::BorrowMut => VarAccess::BorrowMut,
                        }
                    };
                self.declare(
                    &p.name,
                    VarInfo {
                        ty: p.ty.clone(),
                        access,
                        is_const_gross: is_all_caps_const(&p.name),
                        is_self: false,
                        from_self: false,
                    },
                );
            }
        }

        for stmt in &f.body {
            self.check_stmt(stmt)?;
        }

        self.pop_scope();
        self.current_fn_name = prev_fn;
        self.active_generics = prev_generics;
        self.arithmetic_generics = prev_arith;
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &Stmt) -> Result<(), PhosError> {
        match stmt {
            Stmt::With { name, span, body } => {
                crate::object_blocks::check_with(
                    name,
                    self.lookup(name)
                        .is_some_and(|v| v.access == VarAccess::BorrowRead),
                    self.file,
                    *span,
                )?;
                self.mark_mut_binding_name(name);
                crate::object_blocks::visit_entries(body, &mut |e| self.check_expr(e))
            }
            Stmt::Extern { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => Ok(()),
            Stmt::Bind {
                name, ty, value, ..
            } => {
                self.check_expr(value)?;
                let inferred = ty.clone().or_else(|| self.infer_expr_type(value));
                let access = self.binding_access_for_value(value, inferred.as_ref());
                self.declare(
                    name,
                    VarInfo {
                        ty: inferred,
                        access,
                        is_const_gross: is_all_caps_const(name),
                        is_self: false,
                        from_self: access != VarAccess::Owned
                            && self.self_borrow_source(value).is_some(),
                    },
                );
                Ok(())
            }
            Stmt::Assign {
                target,
                ty,
                value,
                span,
            } => {
                self.check_expr(value)?;
                if let Expr::Ident(name, _) = target
                    && self.lookup(name).is_none()
                {
                    let inferred = ty.clone().or_else(|| self.infer_expr_type(value));
                    let access = self.binding_access_for_value(value, inferred.as_ref());
                    self.declare(
                        name,
                        VarInfo {
                            ty: inferred,
                            access,
                            is_const_gross: is_all_caps_const(name),
                            is_self: false,
                            from_self: access != VarAccess::Owned
                                && self.self_borrow_source(value).is_some(),
                        },
                    );
                    return Ok(());
                }
                self.check_mutation_target(target, *span)?;
                self.mark_mut_binding_expr(target);
                self.check_target_subexprs(target)?;
                // If assigning to an owned non-primitive target, require `!take`/`!copy`/fresh value
                if self.target_expects_owned_value(target) {
                    self.check_owned_value_required(value, "Zuweisung", None)?;
                }
                if let Expr::Ident(name, _) = target
                    && let Some(published) = self.published_here.last_mut()
                {
                    published.remove(name);
                }
                Ok(())
            }
            Stmt::CompoundAssign {
                target,
                value,
                span,
                ..
            } => {
                self.check_expr(value)?;
                self.check_mutation_target(target, *span)?;
                self.mark_mut_binding_expr(target);
                self.check_target_subexprs(target)?;
                Ok(())
            }
            Stmt::Return { value, span } => {
                if let Some(v) = value {
                    self.check_expr(v)?;
                }
                if let Some(kind @ (AttachKind::Read | AttachKind::Mut)) = self.return_borrow {
                    let source = value.as_ref().and_then(|v| self.self_borrow_source(v));
                    if source.is_none()
                        || (kind == AttachKind::Mut && source != Some(VarAccess::BorrowMut))
                    {
                        return Err(self.err(
                            *span,
                            format!("Geliehene Rückgabe (`!{}`) muss aus `self` stammen und zur Rückgabemutabilität passen.", attach_label(kind)),
                        ));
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
                for (cond, body) in branches {
                    self.check_expr(cond)?;
                    self.push_scope();
                    for s in body {
                        self.check_stmt(s)?;
                    }
                    self.pop_scope();
                }
                if let Some(eb) = else_body {
                    self.push_scope();
                    for s in eb {
                        self.check_stmt(s)?;
                    }
                    self.pop_scope();
                }
                Ok(())
            }
            Stmt::While { cond, body, .. } => {
                self.check_expr(cond)?;
                self.push_scope();
                for s in body {
                    self.check_stmt(s)?;
                }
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
                self.check_expr(iter)?;
                let iter_owned = matches!(
                    iter,
                    Expr::Range { .. }
                        | Expr::Attach {
                            kind: AttachKind::Take,
                            ..
                        }
                );
                let (first_ty, second_ty) = match iter {
                    Expr::Range { .. } => (
                        Some(TypeExpr::Named {
                            path: vec!["int".to_string()],
                            args: vec![],
                            span: iter.span(),
                        }),
                        None,
                    ),
                    _ => self.infer_iter_types(iter, second.is_some()),
                };
                let first_acc = if iter_owned || first_ty.as_ref().is_some_and(|t| self.copies(t)) {
                    VarAccess::Owned
                } else {
                    VarAccess::BorrowRead
                };
                let second_acc = if iter_owned || second_ty.as_ref().is_some_and(|t| self.copies(t))
                {
                    VarAccess::Owned
                } else {
                    VarAccess::BorrowRead
                };
                self.push_scope();
                if let Some(second_name) = second {
                    self.declare(
                        var,
                        VarInfo {
                            ty: first_ty,
                            access: first_acc,
                            is_const_gross: is_all_caps_const(var),
                            is_self: false,
                            from_self: false,
                        },
                    );
                    self.declare(
                        second_name,
                        VarInfo {
                            ty: second_ty,
                            access: second_acc,
                            is_const_gross: is_all_caps_const(second_name),
                            is_self: false,
                            from_self: false,
                        },
                    );
                } else {
                    self.declare(
                        var,
                        VarInfo {
                            ty: first_ty,
                            access: first_acc,
                            is_const_gross: is_all_caps_const(var),
                            is_self: false,
                            from_self: false,
                        },
                    );
                }
                for s in body {
                    self.check_stmt(s)?;
                }
                self.pop_scope();
                Ok(())
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => self.check_match(scrutinee.as_ref(), arms, false),
            Stmt::Start { tasks, .. } => {
                for task in tasks {
                    self.check_stmt(task)?;
                    if self.scopes.len() > 1 {
                        self.check_start_task_snapshots(task)?;
                    }
                }
                Ok(())
            }
            Stmt::Wait { tasks, .. } => {
                for task in tasks {
                    self.check_stmt(task)?;
                }
                Ok(())
            }
            Stmt::Drop { expr, span } => {
                self.check_expr(expr)?;
                if let Expr::Ident(name, _) = expr
                    && let Some(info) = self.lookup(name)
                    && info.access != VarAccess::Owned
                {
                    return Err(self
                        .err(
                            *span,
                            format!(
                                "Nur eigene Werte dürfen mit `!drop` freigegeben werden — `{name}` ist nur ausgeliehen."
                            ),
                        )
                        .with_hint(
                            "Freigabe per `!drop` ist nur auf eigenen Variablen oder `!take`-Parametern möglich.",
                        ));
                }
                Ok(())
            }
            Stmt::Expr {
                expr:
                    Expr::Attach {
                        expr,
                        kind: AttachKind::Pub,
                        span,
                    },
                ..
            } => {
                self.check_expr(expr)?;
                // Deliberately narrow first version: explicit, whole,
                // owned named binding. No projections, aliases, inferred
                // optional smart casts, or borrowed call returns.
                let Expr::Ident(name, _) = expr.as_ref() else {
                    return Err(self.err(
                        *span,
                        "`!pub` erwartet eine eigene benannte Ereignisvariable.",
                    ));
                };
                let Some(info) = self.lookup(name) else {
                    return Err(self.err(
                        *span,
                        "`!pub` erwartet eine eigene benannte Ereignisvariable.",
                    ));
                };
                let valid = info.access == VarAccess::Owned
                    && !info.is_self
                    && matches!(&info.ty, Some(TypeExpr::Named { path, args, .. })
                        if args.is_empty() && path.len() == 1
                        && self.event_types.contains(&path[0])
                        && !self.active_generics.contains_key(&path[0]));
                if !valid {
                    return Err(self.err(*span,
                        "`!pub` erwartet eine eigene Variable eines lokalen, nicht-generischen Ereignistyps."));
                }
                if !info.ty.as_ref().is_some_and(|ty| self.copies(ty))
                    && let Some(published) = self.published_here.last_mut()
                {
                    published.insert(name.clone());
                }
                Ok(())
            }
            Stmt::Expr { expr, .. } => self.check_expr(expr),
        }
    }

    fn check_expr(&mut self, expr: &Expr) -> Result<(), PhosError> {
        match expr {
            Expr::Int(_, _)
            | Expr::Float(_, _)
            | Expr::Str(_, _)
            | Expr::Bool(_, _)
            | Expr::ModuleAccess { .. } => Ok(()),
            Expr::Ident(name, span) => {
                if self
                    .published_here
                    .last()
                    .is_some_and(|published| published.contains(name))
                {
                    return Err(self.err(*span, format!(
                        "Ereignisvariable `{name}` wurde bereits mit `!pub` veröffentlicht und ihr Besitz übertragen."
                    )));
                }
                Ok(())
            }
            Expr::Quantity { .. } | Expr::UnitNumber(..) | Expr::Embed(..) => Ok(()),
            Expr::Cast(e, _)
            | Expr::UnitWrap(_, e, _)
            | Expr::UnitRaw(e, _)
            | Expr::Convert(e, ..) => self.check_expr(e),
            Expr::Format(xs, _) => {
                for e in xs {
                    self.check_expr(e)?;
                }
                Ok(())
            }
            Expr::Map(pairs, _) => {
                for (k, v) in pairs {
                    self.check_expr(k)?;
                    self.check_expr(v)?;
                }
                Ok(())
            }
            Expr::Object { head, body, .. } => {
                self.check_expr(head)?;
                crate::object_blocks::visit_entries(body, &mut |e| self.check_expr(e))
            }
            Expr::OrMatch {
                expr,
                arms,
                err_name,
                ..
            } => {
                self.check_expr(expr)?;
                let err_ty = self
                    .infer_expr_type(expr)
                    .and_then(|ty| crate::errors_opt::is_result_type(&ty).map(|(_, e)| e.clone()));
                for arm in arms {
                    self.push_scope();
                    self.declare(
                        err_name,
                        VarInfo {
                            ty: err_ty.clone(),
                            access: VarAccess::Owned,
                            is_const_gross: false,
                            is_self: false,
                            from_self: false,
                        },
                    );
                    let mut ignored = Vec::new();
                    self.bind_pattern(&arm.pattern, err_ty.as_ref(), MatchMode::Take, &mut ignored);
                    match &arm.body {
                        MatchBody::Expr(e) => self.check_expr(e)?,
                        MatchBody::Block(b) => {
                            for st in b {
                                self.check_stmt(st)?;
                            }
                        }
                    }
                    self.pop_scope();
                }
                Ok(())
            }
            Expr::List(items, _) => {
                for item in items {
                    self.check_expr(item)?;
                    self.check_owned_value_required(item, "Listen-Element", None)?;
                }
                Ok(())
            }
            Expr::Field {
                inferred_variant: true,
                ..
            } => Ok(()),
            Expr::Field { object, .. } => self.check_expr(object),
            Expr::Index { object, index, .. } => {
                self.check_expr(object)?;
                self.check_expr(index)
            }
            Expr::Range { start, end, .. } => {
                self.check_expr(start)?;
                self.check_expr(end)
            }
            Expr::Unary { expr, .. } | Expr::Try { expr, .. } => self.check_expr(expr),
            Expr::Binary {
                op,
                left,
                right,
                span,
            } => {
                self.check_expr(left)?;
                self.check_expr(right)?;
                // A None test inspects the discriminant without comparing payloads.
                if matches!(op, BinaryOp::Eq | BinaryOp::Ne)
                    && !crate::errors_opt::is_none_literal(left)
                    && !crate::errors_opt::is_none_literal(right)
                {
                    for operand in [left, right] {
                        if let Some(ty) = self.infer_expr_type(operand) {
                            self.check_equality(&ty, *span)?;
                        }
                    }
                }
                self.check_binary_implicit_copy(*op, left, right)?;
                Ok(())
            }
            Expr::OrElse { expr, fallback, .. } => {
                self.check_expr(expr)?;
                self.check_expr(fallback)
            }
            Expr::Attach { expr, kind, span } => {
                self.check_expr(expr)?;
                if matches!(kind, AttachKind::Copy | AttachKind::Take)
                    && (expr.is_slice_range()
                        || self.infer_expr_type(expr).is_some_and(|ty| ty.is_slice()))
                {
                    return Err(self.err(
                        *span,
                        "Ein geliehener Slice erlaubt weder `!copy` noch `!take`.",
                    ));
                }
                match kind {
                    AttachKind::Pub | AttachKind::Sub => {
                        return Err(self.err(*span,
                            "`!pub` ist nur als eigene Anweisung und `!sub` nur als Parameterzusatz erlaubt."));
                    }
                    AttachKind::Drop => {
                        return Err(self
                            .err(
                                *span,
                                "`!drop` ist nur als eigenes Statement erlaubt (z. B. `backup!drop`), nicht innerhalb eines Ausdrucks.",
                            ));
                    }
                    AttachKind::Mut => {
                        self.check_mut_borrow_allowed(expr, *span)?;
                        self.mark_mut_binding_expr(expr);
                    }
                    AttachKind::Take => {
                        if let Some(name) = root_ident(expr)
                            && let Some(info) = self.lookup(name)
                            && info.access != VarAccess::Owned
                        {
                            return Err(self
                                .err(
                                    *span,
                                    format!(
                                        "Ausgeliehene Variable `{name}` darf nicht per `!take` verschoben werden — der Aufrufer besitzt sie nicht."
                                    ),
                                )
                                .with_hint(format!(
                                    "Nutze `{name}!copy` für eine eigene Kopie oder verlange `!take` in der Signatur."
                                )));
                        }
                    }
                    AttachKind::Read => {}
                    AttachKind::Copy => {
                        let ty = self.infer_expr_type(expr);
                        self.ensure_copyable(ty.as_ref(), *span, "Kopie mit `!copy`")?;
                    }
                }
                Ok(())
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.check_match(scrutinee.as_deref(), arms, true),
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                for (cond, body) in branches {
                    self.check_expr(cond)?;
                    self.push_scope();
                    for s in body {
                        self.check_stmt(s)?;
                    }
                    self.pop_scope();
                }
                self.push_scope();
                for s in else_body {
                    self.check_stmt(s)?;
                }
                self.pop_scope();
                Ok(())
            }
            Expr::ForeignBlock { inputs, .. } => {
                for inp in inputs {
                    self.check_expr(inp)?;
                }
                Ok(())
            }
            Expr::Call { callee, args, span } => self.check_call(callee, args, *span),
        }
    }

    fn check_call(&mut self, callee: &Expr, args: &[CallArg], span: Span) -> Result<(), PhosError> {
        self.check_expr(callee)?;
        for arg in args {
            self.check_expr(&arg.value)?;
        }

        // 1. Struct literal constructor (`User(...)`, `model:User(...)`, or named args)
        if self.is_struct_constructor(callee, args) {
            for arg in args {
                self.check_owned_value_required(&arg.value, "Struct-Feld", arg.name.as_deref())?;
            }
            return Ok(());
        }

        self.check_generic_equality(callee, args, span)?;
        self.check_generic_clone_bounds(callee, args, span)?;

        // 2. Method / static call via `obj.member(...)`
        if let Expr::Field {
            object,
            field,
            inferred_variant,
            ..
        } = callee
        {
            if *inferred_variant {
                for arg in args {
                    self.check_owned_value_required(
                        &arg.value,
                        &format!("Enum-Variante `{field}`"),
                        arg.name.as_deref(),
                    )?;
                }
                return Ok(());
            }
            if field == "__before_free__" {
                return Err(self
                    .err(
                        span,
                        "`__before_free__` wird automatisch vom Compiler vor der Freigabe aufgerufen und darf nicht manuell aufgerufen werden.",
                    )
                    .with_hint(
                        "Nutze `wert!drop`, um eine Ressource sofort deterministisch freizugeben.",
                    ));
            }

            // Static type method or enum variant constructor (`FileHandle.open(...)`, `Color.Rgb(...)`)
            if let Some(type_name) = self.as_type_path_name(object) {
                if let Some(sig) = self.lookup_typed_method(&type_name, field) {
                    self.check_call_args(args, &sig.params, field)?;
                    return Ok(());
                }
                if self.is_enum_variant(&type_name, field) {
                    for arg in args {
                        self.check_owned_value_required(
                            &arg.value,
                            &format!("Enum-Variante `{type_name}.{field}`"),
                            arg.name.as_deref(),
                        )?;
                    }
                    return Ok(());
                }
                return Ok(());
            }

            // Instance method call `obj.method(...)`
            let recv_type = self.infer_expr_type(object);
            let is_list_recv = recv_type.as_ref().is_some_and(is_list_type);
            let user_sig = self.lookup_instance_method(recv_type.as_ref(), field);

            if let Some(sig) = user_sig {
                match sig.self_mode {
                    SelfMode::Mut => {
                        self.check_mut_method_receiver(object, field, span)?;
                        self.mark_mut_binding_expr(object);
                    }
                    SelfMode::Take => self.check_take_method_receiver(object, field, span)?,
                    SelfMode::Read | SelfMode::None => {}
                }
                self.check_call_args(args, &sig.params, field)?;
                return Ok(());
            }

            // Built-in `List` / `Map` / `Str` mutating methods
            if is_builtin_mutating_method(field) {
                self.check_mut_method_receiver(object, field, span)?;
                self.mark_mut_binding_expr(object);
                if (is_list_recv || matches!(field.as_str(), "append" | "push"))
                    && matches!(field.as_str(), "append" | "push")
                    && let Some(first) = args.first()
                {
                    self.check_owned_value_required(&first.value, &format!("`{field}`"), None)?;
                }
            }
            return Ok(());
        }

        // 3. Module access call (`model:wrap(...)`, `service:load_bonus(...)`)
        if let Expr::ModuleAccess { module, member, .. } = callee {
            if let Some(api) = self.external_apis.get(module)
                && let Some(passes) = api.fn_params.get(member)
            {
                self.check_call_args(args, passes, member)?;
            }
            return Ok(());
        }

        // 4. Direct local function call (`store(...)`, `level_up(...)`, `render(...)`)
        if let Expr::Ident(name, _) = callee
            && let Some(passes) = self.own_api.fn_params.get(name).cloned()
        {
            self.check_call_args(args, &passes, name)?;
        }

        Ok(())
    }

    fn check_call_args(
        &self,
        args: &[CallArg],
        passes: &[ParamPass],
        fn_name: &str,
    ) -> Result<(), PhosError> {
        for (arg, pass) in args.iter().zip(passes.iter()) {
            match pass {
                ParamPass::BorrowMut => {
                    let already_mut = matches!(
                        &arg.value,
                        Expr::Attach {
                            kind: AttachKind::Mut,
                            ..
                        }
                    ) || self.expr_is_mut_borrow(&arg.value);
                    if !already_mut {
                        return Err(self
                            .err(
                                arg.value.span(),
                                format!(
                                    "Aufruf von `{fn_name}` erwartet `!mut` für diesen Parameter."
                                ),
                            )
                            .with_hint(
                                "Übergib das Argument explizit mit `!mut` (z. B. `var!mut`).",
                            ));
                    }
                }
                ParamPass::OwnedMove => {
                    self.check_owned_value_required(
                        &arg.value,
                        &format!("Parameter von `{fn_name}`"),
                        None,
                    )?;
                }
                ParamPass::BorrowRead => match &arg.value {
                    Expr::Attach {
                        kind: AttachKind::Take,
                        span,
                        ..
                    } => {
                        return Err(self.err(
                            *span,
                            format!(
                                "Parameter von `{fn_name}` leiht nur lesend aus (`!read`) — `!take` ist hier nicht erlaubt."
                            ),
                        ));
                    }
                    Expr::Attach {
                        kind: AttachKind::Mut,
                        span,
                        ..
                    } => {
                        return Err(self.err(
                            *span,
                            format!(
                                "Parameter von `{fn_name}` leiht nur lesend aus (`!read`) — `!mut` ist hier nicht erlaubt."
                            ),
                        ));
                    }
                    _ => {}
                },
                ParamPass::Value => {
                    if let Expr::Attach {
                        kind: AttachKind::Mut,
                        span,
                        ..
                    } = &arg.value
                    {
                        return Err(self.err(
                            *span,
                            format!("Parameter von `{fn_name}` erwartet keinen `!mut`-Zugriff."),
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn check_owned_value_required(
        &self,
        expr: &Expr,
        context: &str,
        field_name: Option<&str>,
    ) -> Result<(), PhosError> {
        match expr {
            // Explicit ownership transfer or copy: always OK
            Expr::Attach {
                kind: AttachKind::Take | AttachKind::Copy,
                ..
            } => Ok(()),
            // Explicit borrow passed where owned value is required: error
            Expr::Attach {
                kind: a @ (AttachKind::Read | AttachKind::Mut),
                span,
                ..
            } => {
                let target_desc = match field_name {
                    Some(f) => format!("{context} `{f}`"),
                    None => context.to_string(),
                };
                Err(self
                    .err(
                        *span,
                        format!(
                            "{target_desc} erwartet eigenen Besitz (`!take`), keine Ausleihe (`!{}`).",
                            attach_label(*a)
                        ),
                    )
                    .with_hint("Nutze `!take` (Besitz übergeben) oder `!copy` (Kopie anlegen)."))
            }
            // Bare variable: primitive auto-copies; non-primitive MUST use `!take` or `!copy`!
            Expr::Ident(name, span) => {
                if name == "None" {
                    return Ok(());
                }
                if let Some(info) = self.lookup(name) {
                    if let Some(ty) = &info.ty
                        && self.copies(ty)
                    {
                        return Ok(());
                    }
                    let target_desc = match field_name {
                        Some(f) => format!("{context} `{f}`"),
                        None => context.to_string(),
                    };
                    return Err(self
                        .err(
                            *span,
                            format!(
                                "{target_desc} übernimmt Besitz — nicht-primitive Variable `{name}` muss explizit mit `!take` oder `!copy` übergeben werden."
                            ),
                        )
                        .with_hint(format!(
                            "Schreibe `{name}!take` (Besitz übergeben) oder `{name}!copy` (unabhängige Kopie)."
                        )));
                }
                Ok(())
            }
            // Field access (`box.user`): primitive auto-copies; non-primitive needs `!copy`
            Expr::Field { object, field, .. } => {
                if self.is_static_field_value(object, field) {
                    return Ok(());
                }
                if let Some(ty) = self.infer_expr_type(expr)
                    && !self.copies(&ty)
                {
                    let target_desc = match field_name {
                        Some(f) => format!("{context} `{f}`"),
                        None => context.to_string(),
                    };
                    return Err(self
                        .err(
                            expr.span(),
                            format!(
                                "{target_desc} übernimmt Besitz — nicht-primitives Feld braucht explizites `!copy`."
                            ),
                        )
                        .with_hint("Hänge `!copy` an den Feldzugriff an."));
                }
                Ok(())
            }
            Expr::OrElse { expr, fallback, .. } => {
                if !self.or_else_inner_is_copy(expr, fallback, None) {
                    self.check_owned_value_required(expr, context, field_name)?;
                    self.check_owned_value_required(fallback, context, field_name)?;
                }
                Ok(())
            }
            // Fresh expressions (literals, calls, constructors, binary/unary ops, match, etc.)
            _ => Ok(()),
        }
    }

    fn check_mutation_target(&self, target: &Expr, span: Span) -> Result<(), PhosError> {
        let Some(root) = root_ident(target) else {
            return Ok(());
        };
        let Some(info) = self.lookup(root) else {
            return Ok(());
        };
        if info.is_self && info.access == VarAccess::BorrowRead {
            return Err(self
                .err(
                    span,
                    format!(
                        "Methode `{}` verändert `self`, hat aber kein `self!mut` in der Signatur.",
                        self.current_fn_name
                    ),
                )
                .with_hint(
                    "Ändere die Signatur auf `self!mut` (in Phos gibt es keine Ausnahmen für `self`).",
                ));
        }
        if info.is_const_gross {
            return Err(self
                .err(
                    span,
                    format!("Feste GROSS-Bindung `{root}` darf nicht verändert werden."),
                )
                .with_hint("Nutze einen kleingeschriebenen Namen für änderbare Werte."));
        }
        if info.access == VarAccess::BorrowRead {
            return Err(self
                .err(
                    span,
                    format!(
                        "Lesend ausgeliehene Variable `{root}` (`!read`) darf nicht verändert werden."
                    ),
                )
                .with_hint(
                    "Nutze `!mut` in der Signatur oder erstelle eine eigene Kopie mit `!copy`.",
                ));
        }
        Ok(())
    }

    fn check_mut_borrow_allowed(&self, expr: &Expr, span: Span) -> Result<(), PhosError> {
        let Some(root) = root_ident(expr) else {
            return Ok(());
        };
        let Some(info) = self.lookup(root) else {
            return Ok(());
        };
        if info.is_self && info.access == VarAccess::BorrowRead {
            return Err(self
                .err(
                    span,
                    format!(
                        "Methode `{}` leiht `self` mit `!mut` aus, hat aber kein `self!mut` in der Signatur.",
                        self.current_fn_name
                    ),
                )
                .with_hint(
                    "Ändere die Signatur auf `self!mut` (in Phos gibt es keine Ausnahmen für `self`).",
                ));
        }
        if info.is_const_gross {
            return Err(self
                .err(
                    span,
                    format!(
                        "Feste GROSS-Bindung `{root}` darf nicht mit `!mut` ausgeliehen werden."
                    ),
                )
                .with_hint(
                    "GROSS-Bindungen sind unveränderbar (erlaubt sind Lesen, `!copy`, `!take` und `!drop`).",
                ));
        }
        if info.access == VarAccess::BorrowRead {
            return Err(self
                .err(
                    span,
                    format!(
                        "Lesend ausgeliehene Variable `{root}` (`!read`) darf nicht mit `!mut` weitergegeben werden."
                    ),
                )
                .with_hint(
                    "Deklariere den Parameter mit `!mut` oder erstelle eine eigene Kopie mit `!copy`.",
                ));
        }
        Ok(())
    }

    fn check_mut_method_receiver(
        &self,
        object: &Expr,
        method: &str,
        span: Span,
    ) -> Result<(), PhosError> {
        let Some(root) = root_ident(object) else {
            return Ok(());
        };
        let Some(info) = self.lookup(root) else {
            return Ok(());
        };
        if info.is_self && info.access == VarAccess::BorrowRead {
            return Err(self
                .err(
                    span,
                    format!(
                        "Methode `{}` ruft `self!mut`-Methode `{method}` auf `self` auf, hat aber selbst kein `self!mut`.",
                        self.current_fn_name
                    ),
                )
                .with_hint(
                    "Ändere die Signatur auf `self!mut` (in Phos gibt es keine Ausnahmen für `self`).",
                ));
        }
        if info.is_const_gross {
            return Err(self
                .err(
                    span,
                    format!(
                        "Feste GROSS-Bindung `{root}` kann nicht mit `self!mut`-Methode `{method}` verändert werden."
                    ),
                )
                .with_hint("GROSS-Bindungen sind unveränderbar."));
        }
        if info.access == VarAccess::BorrowRead {
            return Err(self
                .err(
                    span,
                    format!(
                        "Lesend ausgeliehene Variable `{root}` (`!read`) erlaubt keinen Aufruf der `self!mut`-Methode `{method}`."
                    ),
                )
                .with_hint(
                    "Nutze `!mut` in der Signatur oder erstelle eine eigene Kopie mit `!copy`.",
                ));
        }
        Ok(())
    }

    fn check_take_method_receiver(
        &self,
        object: &Expr,
        method: &str,
        span: Span,
    ) -> Result<(), PhosError> {
        if let Expr::Ident(name, _) = object
            && let Some(info) = self.lookup(name)
            && info.access != VarAccess::Owned
        {
            return Err(self
                .err(
                    span,
                    format!(
                        "Methode `{method}` übernimmt Besitz (`self!take`), aber `{name}` ist nur ausgeliehen."
                    ),
                )
                .with_hint(format!(
                    "Nutze `{name}!copy` oder verlange `!take` in der Signatur."
                )));
        }
        Ok(())
    }

    fn check_target_subexprs(&mut self, target: &Expr) -> Result<(), PhosError> {
        match target {
            Expr::Field { object, .. } => self.check_target_subexprs(object),
            Expr::Index { object, index, .. } => {
                self.check_target_subexprs(object)?;
                self.check_expr(index)
            }
            _ => Ok(()),
        }
    }

    fn target_expects_owned_value(&self, target: &Expr) -> bool {
        match target {
            Expr::Ident(name, _) => self.lookup(name).is_some_and(|info| {
                info.access == VarAccess::Owned && info.ty.as_ref().is_some_and(|t| !self.copies(t))
            }),
            Expr::Field { .. } => self
                .infer_expr_type(target)
                .is_some_and(|t| !self.copies(&t)),
            _ => false,
        }
    }

    fn self_borrow_source(&self, value: &Expr) -> Option<VarAccess> {
        match value {
            Expr::OrElse { expr, fallback, .. } => {
                self.self_borrow_source(expr)?;
                self.self_borrow_source(fallback)?;
                Some(VarAccess::BorrowRead)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let subject = scrutinee.as_deref();
                let ty = subject.and_then(|e| self.infer_expr_type(e));
                let mode = subject
                    .map(|e| self.match_mode_for_scrutinee(e, ty.as_ref()))
                    .unwrap_or(MatchMode::Take);
                let mut result = None;
                for arm in arms {
                    let MatchBody::Expr(expr) = &arm.body else {
                        return None;
                    };
                    let mut bindings = Vec::new();
                    self.collect_pattern_bindings(
                        &arm.pattern,
                        ty.as_ref(),
                        true,
                        mode,
                        &mut bindings,
                    );
                    let source = if let Expr::Ident(name, _) = expr
                        && let Some((_, info)) = bindings.iter().find(|(key, _)| key == name)
                    {
                        let owner = self.self_borrow_source(subject?)?;
                        match info.access {
                            VarAccess::Owned => return None,
                            VarAccess::BorrowMut if owner != VarAccess::BorrowMut => return None,
                            access => access,
                        }
                    } else {
                        self.self_borrow_source(expr)?
                    };
                    result = Some(if result == Some(VarAccess::BorrowRead) {
                        VarAccess::BorrowRead
                    } else {
                        source
                    });
                }
                result
            }
            Expr::Ident(name, _) => {
                let info = self.lookup(name)?;
                info.from_self.then_some(info.access)
            }
            Expr::Field { object, .. } | Expr::Index { object, .. } => {
                self.self_borrow_source(object)
            }
            Expr::Attach {
                expr,
                kind: AttachKind::Read,
                ..
            } => self.self_borrow_source(expr).map(|_| VarAccess::BorrowRead),
            Expr::Attach {
                expr,
                kind: AttachKind::Mut,
                ..
            } => self
                .self_borrow_source(expr)
                .filter(|a| *a == VarAccess::BorrowMut),
            Expr::Call { callee, .. } => {
                let Expr::Field { object, .. } = callee.as_ref() else {
                    return None;
                };
                let source = self.self_borrow_source(object)?;
                match self.lookup_call_return(callee)?.attach {
                    Some(AttachKind::Read) => Some(VarAccess::BorrowRead),
                    Some(AttachKind::Mut) if source == VarAccess::BorrowMut => Some(source),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn binding_access_for_value(&self, value: &Expr, inferred_ty: Option<&TypeExpr>) -> VarAccess {
        if value.is_slice_range()
            || inferred_ty.is_some_and(TypeExpr::is_slice) && matches!(value, Expr::List(..))
        {
            return VarAccess::BorrowRead;
        }
        match value {
            Expr::Attach {
                kind: AttachKind::Read,
                ..
            } => VarAccess::BorrowRead,
            Expr::Attach {
                kind: AttachKind::Mut,
                ..
            } => VarAccess::BorrowMut,
            Expr::Attach {
                kind: AttachKind::Take | AttachKind::Copy,
                ..
            } => VarAccess::Owned,
            Expr::Ident(name, _) if name != "None" => {
                if self.lookup(name).is_none() {
                    VarAccess::Owned
                } else if let Some(ty) = inferred_ty
                    && self.copies(ty)
                {
                    VarAccess::Owned
                } else {
                    VarAccess::BorrowRead
                }
            }
            Expr::Field { object, field, .. } => {
                if self.is_static_field_value(object, field) {
                    VarAccess::Owned
                } else if let Some(ty) = inferred_ty
                    && !self.copies(ty)
                {
                    VarAccess::BorrowRead
                } else {
                    VarAccess::Owned
                }
            }
            Expr::Call { callee, .. } => {
                match self.lookup_call_return(callee).and_then(|r| r.attach) {
                    Some(AttachKind::Read) => VarAccess::BorrowRead,
                    Some(AttachKind::Mut) => VarAccess::BorrowMut,
                    _ => VarAccess::Owned,
                }
            }
            Expr::OrElse { expr, fallback, .. } => {
                if self.or_else_inner_is_copy(expr, fallback, inferred_ty) {
                    VarAccess::Owned
                } else if self.expr_borrows_existing(expr) || self.expr_borrows_existing(fallback) {
                    VarAccess::BorrowRead
                } else {
                    VarAccess::Owned
                }
            }
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                if let Some(ty) = inferred_ty
                    && !self.copies(ty)
                    && self.if_expr_is_borrow_read(branches, else_body, inferred_ty)
                {
                    VarAccess::BorrowRead
                } else {
                    VarAccess::Owned
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.match_expr_result_access(scrutinee.as_deref(), arms),
            _ => VarAccess::Owned,
        }
    }

    fn or_else_inner_is_copy(
        &self,
        expr: &Expr,
        fallback: &Expr,
        inferred_ty: Option<&TypeExpr>,
    ) -> bool {
        if let Some(ty) = self
            .infer_expr_type(expr)
            .and_then(|t| unwrap_result_or_optional(&t))
            && self.copies(&ty)
        {
            return true;
        }
        if let Some(ty) = self.infer_expr_type(fallback)
            && self.copies(&ty)
        {
            return true;
        }
        inferred_ty.is_some_and(|t| self.copies(t))
    }

    fn is_static_field_expr(&self, object: &Expr) -> bool {
        self.as_type_path_name(object).is_some()
    }

    fn is_rooted_in_declared_var(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Ident(name, _) => name != "None" && self.lookup(name).is_some(),
            Expr::Field { object, .. } => {
                !self.is_static_field_expr(object) && self.is_rooted_in_declared_var(object)
            }
            Expr::Index { object, .. } => self.is_rooted_in_declared_var(object),
            Expr::Attach {
                expr: inner, kind, ..
            } => {
                matches!(kind, AttachKind::Read | AttachKind::Mut)
                    && self.is_rooted_in_declared_var(inner)
            }
            Expr::Call { callee, .. } => {
                matches!(
                    self.lookup_call_return(callee).and_then(|r| r.attach),
                    Some(AttachKind::Read | AttachKind::Mut)
                ) && match callee.as_ref() {
                    Expr::Field { object, .. } => self.is_rooted_in_declared_var(object),
                    _ => true,
                }
            }
            Expr::Try { expr: inner, .. } => self.is_rooted_in_declared_var(inner),
            _ => false,
        }
    }

    fn expr_borrows_existing(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Attach { kind, .. } => matches!(kind, AttachKind::Read | AttachKind::Mut),
            Expr::Ident(name, _) => name != "None" && self.lookup(name).is_some(),
            Expr::Field { object, .. } => {
                !self.is_static_field_expr(object) && self.is_rooted_in_declared_var(object)
            }
            Expr::Index { object, .. } => self.is_rooted_in_declared_var(object),
            Expr::Call { callee, .. } => {
                matches!(
                    self.lookup_call_return(callee).and_then(|r| r.attach),
                    Some(AttachKind::Read | AttachKind::Mut)
                ) && match callee.as_ref() {
                    Expr::Field { object, .. } => self.is_rooted_in_declared_var(object),
                    _ => true,
                }
            }
            Expr::Try { expr: inner, .. } => self.is_rooted_in_declared_var(inner),
            Expr::OrElse {
                expr: inner,
                fallback,
                ..
            } => {
                !self.or_else_inner_is_copy(inner, fallback, None)
                    && (self.expr_borrows_existing(inner) || self.expr_borrows_existing(fallback))
            }
            _ => false,
        }
    }

    fn if_expr_is_borrow_read(
        &self,
        branches: &[(Expr, Vec<Stmt>)],
        else_body: &[Stmt],
        inferred_ty: Option<&TypeExpr>,
    ) -> bool {
        let mut saw_value = false;
        for body in branches
            .iter()
            .map(|(_, b)| b.as_slice())
            .chain(std::iter::once(else_body))
        {
            if crate::errors_opt::always_exits(body) {
                continue;
            }
            let [Stmt::Expr { expr, .. }] = body else {
                return false;
            };
            if self.binding_access_for_value(expr, inferred_ty) != VarAccess::BorrowRead {
                return false;
            }
            saw_value = true;
        }
        saw_value
    }

    fn expr_is_mut_borrow(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Call { callee, .. } => {
                self.lookup_call_return(callee).and_then(|r| r.attach) == Some(AttachKind::Mut)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.match_expr_result_access(scrutinee.as_deref(), arms) == VarAccess::BorrowMut,
            _ => false,
        }
    }

    fn is_struct_constructor(&self, callee: &Expr, args: &[CallArg]) -> bool {
        if args.iter().any(|a| a.name.is_some()) {
            return true;
        }
        match callee {
            Expr::Ident(name, _) => self.own_api.structs.contains(name),
            Expr::ModuleAccess { module, member, .. } => self
                .external_apis
                .get(module)
                .is_some_and(|api| api.structs.contains(member)),
            _ => false,
        }
    }

    fn as_type_path_name(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Ident(name, _) => {
                if self.lookup(name).is_none()
                    && (self.own_api.structs.contains(name) || self.own_api.enums.contains(name))
                {
                    Some(name.clone())
                } else {
                    None
                }
            }
            Expr::ModuleAccess { module, member, .. } => {
                if self
                    .external_apis
                    .get(module)
                    .is_some_and(|api| api.structs.contains(member) || api.enums.contains(member))
                {
                    Some(format!("{module}:{member}"))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn is_static_field_value(&self, object: &Expr, field: &str) -> bool {
        if let Some(ty_name) = self.as_type_path_name(object)
            && self.is_enum_variant(&ty_name, field)
        {
            return true;
        }
        if let Expr::Ident(type_name, _) = object
            && self.lookup(type_name).is_none()
            && self.own_api.any_types.contains(type_name)
        {
            return true;
        }
        if let Expr::ModuleAccess { module, member, .. } = object
            && self
                .external_apis
                .get(module)
                .is_some_and(|api| api.any_types.contains(member))
        {
            return true;
        }
        false
    }

    fn is_enum_variant(&self, type_name: &str, variant: &str) -> bool {
        if let Some((m, ty)) = type_name.rsplit_once(':') {
            return ModuleApi::resolve_route(self.external_apis, m)
                .and_then(|api| api.enum_variants.get(ty))
                .is_some_and(|vs| vs.contains_key(variant));
        }
        self.own_api
            .enum_variants
            .get(type_name)
            .is_some_and(|vs| vs.contains_key(variant))
    }

    fn lookup_typed_method(&self, type_name: &str, method: &str) -> Option<MethodSig> {
        let external = |module: &str, api: &ModuleApi, owner: &str| {
            let key = (owner.to_string(), method.to_string());
            let mut sig = api.typed_methods.get(&key)?.clone();
            api.qualify_method_return(module, &key, &mut sig);
            Some(sig)
        };
        if let Some((module, owner)) = type_name.rsplit_once(':') {
            return external(
                module,
                ModuleApi::resolve_route(self.external_apis, module)?,
                owner,
            );
        }
        self.own_api
            .typed_methods
            .get(&(type_name.to_string(), method.to_string()))
            .cloned()
            .or_else(|| {
                self.external_apis
                    .iter()
                    .find_map(|(module, api)| external(module, api, type_name))
            })
    }

    fn lookup_instance_method(
        &self,
        recv_ty: Option<&TypeExpr>,
        method: &str,
    ) -> Option<MethodSig> {
        if let Some(TypeExpr::Named { path, .. }) = recv_ty {
            if let [generic] = path.as_slice()
                && let Some(req) = self
                    .own_api
                    .requirements
                    .get(&self.current_fn_name)
                    .and_then(|needs| {
                        needs
                            .iter()
                            .find(|need| need.generic == *generic && need.method == method)
                    })
            {
                return Some(MethodSig {
                    self_mode: if req.mutable {
                        SelfMode::Mut
                    } else {
                        SelfMode::Read
                    },
                    params: req.params.iter().map(param_pass_mode).collect(),
                    ret: req.result.clone().map(|ty| ReturnType {
                        span: ty.span(),
                        ty,
                        attach: req.result_borrow,
                    }),
                });
            }
            let key = if path.len() >= 2 {
                format!("{}:{}", path[0], path[1])
            } else {
                path[0].clone()
            };
            if let Some(sig) = self.lookup_typed_method(&key, method) {
                return Some(sig);
            }
            // Never guess a transitive receiver's method from a namesake.
            if let [route, _] = path.as_slice()
                && route.contains(':')
            {
                return None;
            }
            if path.len() >= 2
                && let Some(sig) = self.lookup_typed_method(&path[1], method)
            {
                return Some(sig);
            }
        }
        if let Some(sig) = self.own_api.method_sigs.get(method) {
            return Some(sig.clone());
        }
        for api in self.external_apis.values() {
            if let Some(sig) = api.method_sigs.get(method) {
                return Some(sig.clone());
            }
        }
        None
    }

    fn lookup_call_return(&self, callee: &Expr) -> Option<ReturnType> {
        match callee {
            Expr::Ident(name, _) => self.own_api.fn_returns.get(name).cloned().flatten(),
            Expr::ModuleAccess { module, member, .. } => {
                let api = self.external_apis.get(module)?;
                let mut ret = api.fn_returns.get(member).cloned().flatten()?;
                ret.ty = api.qualify_fn_type(&ret.ty, module, member);
                Some(ret)
            }
            Expr::Field { object, field, .. } => {
                let recv_ty = self.infer_expr_type(object);
                self.lookup_instance_method(recv_ty.as_ref(), field)
                    .and_then(|s| s.ret)
            }
            _ => None,
        }
    }

    fn ensure_copyable(
        &self,
        ty: Option<&TypeExpr>,
        span: Span,
        context: &str,
    ) -> Result<(), PhosError> {
        let Some(ty) = ty else {
            let (msg, hint) = format_copy_diagnostic(context, None, None);
            return Err(self.err(span, msg).with_hint(hint));
        };
        if let Err(err) =
            check_type_copyable(ty, &self.own_api, self.external_apis, &self.active_generics)
        {
            let (msg, hint) = format_copy_diagnostic(context, Some(ty), Some(&err));
            return Err(self.err(span, msg).with_hint(hint));
        }
        Ok(())
    }

    fn check_start_task_snapshots(&self, task: &Stmt) -> Result<(), PhosError> {
        let expr = match task {
            Stmt::Bind { value, .. } | Stmt::Expr { expr: value, .. } => value,
            _ => return Ok(()),
        };
        let mut refs = Vec::new();
        collect_referenced_idents(expr, &mut refs);
        let mut seen = HashSet::new();
        for (name, ident_span) in refs {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some((depth, info)) = self.lookup_with_depth(&name)
                && depth >= 1
                && info.access == VarAccess::Owned
            {
                self.ensure_copyable(
                    info.ty.as_ref(),
                    ident_span,
                    &format!("Implizite Kopie von `{name}` für `start:` im inneren Block"),
                )?;
            }
        }
        Ok(())
    }

    fn check_equality(&self, ty: &TypeExpr, span: Span) -> Result<(), PhosError> {
        if let Some(path) = self.own_api.equality_summary(ty, &[]).function_path() {
            return Err(self
                .err(
                    span,
                    format!(
                        "Kein Vergleich mit `==` oder `!=` für `{}` (Pfad: {path}).",
                        crate::copyability::format_type(ty)
                    ),
                )
                .with_hint(
                    "Vergleiche die Datenfelder oder die Ergebnisse der Aufrufe explizit.",
                ));
        }
        Ok(())
    }

    fn check_binary_implicit_copy(
        &self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
    ) -> Result<(), PhosError> {
        if !matches!(
            op,
            BinaryOp::Add
                | BinaryOp::Sub
                | BinaryOp::Mul
                | BinaryOp::FloorDiv
                | BinaryOp::Rem
                | BinaryOp::Div
                | BinaryOp::Shl
                | BinaryOp::Shr
        ) {
            return Ok(());
        }
        let lt = self.infer_expr_type(left);
        let rt = self.infer_expr_type(right);
        if op == BinaryOp::Add
            && (lt.as_ref().is_some_and(is_str_type) || rt.as_ref().is_some_and(is_str_type))
        {
            return Ok(());
        }
        if matches!(op, BinaryOp::Add | BinaryOp::Sub)
            && lt.as_ref().is_some_and(|t| self.is_any_flag_type(t))
        {
            return Ok(());
        }
        for (side, ty) in [(left, lt), (right, rt)] {
            let Expr::Ident(_, side_span) = side else {
                continue;
            };
            let Some(ty) = ty else {
                continue;
            };
            if let TypeExpr::Named { path, args, .. } = &ty
                && path.len() == 1
                && args.is_empty()
                && self.arithmetic_generics.contains(&path[0])
            {
                continue;
            }
            if let Err(err) = check_type_copyable(
                &ty,
                &self.own_api,
                self.external_apis,
                &self.active_generics,
            ) && matches!(err.cause, NonCopyCause::HasBeforeFree(_))
            {
                let (msg, hint) =
                    format_copy_diagnostic("Implizite Kopie im Operator", Some(&ty), Some(&err));
                return Err(self.err(*side_span, msg).with_hint(hint));
            }
        }
        Ok(())
    }

    fn check_generic_equality(
        &self,
        callee: &Expr,
        args: &[CallArg],
        span: Span,
    ) -> Result<(), PhosError> {
        let target = match callee {
            Expr::Ident(name, _) => Some((&self.own_api, name)),
            Expr::ModuleAccess { module, member, .. } => {
                self.external_apis.get(module).map(|api| (api, member))
            }
            _ => None,
        };
        let Some((api, name)) = target else {
            return Ok(());
        };
        let (Some(needs), Some(params)) =
            (api.requirements.get(name), api.fn_param_types.get(name))
        else {
            return Ok(());
        };
        let compared: HashSet<_> = needs
            .iter()
            .filter(|need| need.operator == Some(Operator::Equal))
            .map(|need| need.generic.as_str())
            .collect();
        if compared.is_empty() {
            return Ok(());
        }
        // Different arguments may supply complementary parts of one type,
        // e.g. Ok supplies Result's success type and Err its error type.
        for (param, arg) in params.iter().zip(args) {
            let Some(pattern) = param else { continue };
            let Some(actual) = self.infer_expr_type(&arg.value) else {
                continue;
            };
            let mut result = Ok(());
            crate::copyability::visit_type_args(pattern, &actual, &compared, &mut |_, ty| {
                if result.is_ok() {
                    result = self.check_equality(ty, span);
                }
            });
            result?;
        }
        Ok(())
    }

    fn check_generic_clone_bounds(
        &self,
        callee: &Expr,
        args: &[CallArg],
        span: Span,
    ) -> Result<(), PhosError> {
        let Some(call_info) = self.resolve_generic_call_info(callee) else {
            return Ok(());
        };
        let mut clone_required: Vec<String> = Vec::new();
        for g in &call_info.generics {
            let (name, _) = split_generic_param(g);
            if generic_has_clone_bound(g) && !clone_required.iter().any(|x| x == name) {
                clone_required.push(name.to_string());
            }
        }
        for (slot_opt, gname) in &call_info.inferred_clone {
            let _ = slot_opt;
            if !clone_required.iter().any(|x| x == gname) {
                clone_required.push(gname.clone());
            }
        }
        if clone_required.is_empty() {
            return Ok(());
        }

        let generic_names: HashSet<&str> = call_info
            .generics
            .iter()
            .map(|g| split_generic_param(g).0)
            .chain(call_info.inferred_clone.iter().map(|(_, g)| g.as_str()))
            .collect();
        let mut bindings: HashMap<String, TypeExpr> = HashMap::new();
        for (param_ty, arg) in call_info.param_types.iter().zip(args.iter()) {
            if let (Some(pt), Some(at)) = (param_ty, self.infer_expr_type(&arg.value)) {
                unify_type_args(pt, &at, &generic_names, &mut bindings);
            }
        }
        for (slot_opt, gname) in &call_info.inferred_clone {
            if !bindings.contains_key(gname)
                && let Some(slot) = slot_opt
                && let Some(arg) = args.get(*slot)
                && let Some(at) = self.infer_expr_type(&arg.value)
            {
                bindings.insert(gname.clone(), at);
            }
        }

        for gname in clone_required {
            let context = format!(
                "Aufruf von `{}` erfordert Kopierbarkeit für Typparameter `{gname}`",
                call_info.display_name
            );
            self.ensure_copyable(bindings.get(&gname), span, &context)?;
        }
        Ok(())
    }

    fn resolve_generic_call_info(&self, callee: &Expr) -> Option<GenericCallInfo> {
        match callee {
            Expr::Ident(name, _) => {
                let generics = self.own_api.fn_generics.get(name)?.clone();
                let param_types = self
                    .own_api
                    .fn_param_types
                    .get(name)
                    .cloned()
                    .unwrap_or_default();
                let inferred_clone = self
                    .own_api
                    .requirements
                    .get(name)
                    .map(|needs| {
                        needs
                            .iter()
                            .filter(|n| n.operator == Some(Operator::Clone))
                            .map(|n| (Some(n.slot), n.generic.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                Some(GenericCallInfo {
                    display_name: name.clone(),
                    generics,
                    param_types,
                    inferred_clone,
                })
            }
            Expr::ModuleAccess { module, member, .. } => {
                let api = self.external_apis.get(module)?;
                let generics = api.fn_generics.get(member)?.clone();
                let param_types = api.fn_param_types.get(member).cloned().unwrap_or_default();
                let inferred_clone = api
                    .requirements
                    .get(member)
                    .map(|needs| {
                        needs
                            .iter()
                            .filter(|n| n.operator == Some(Operator::Clone))
                            .map(|n| (Some(n.slot), n.generic.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                Some(GenericCallInfo {
                    display_name: format!("{module}:{member}"),
                    generics,
                    param_types,
                    inferred_clone,
                })
            }
            Expr::Field { object, field, .. } => {
                if let Some(ty_name) = self.as_type_path_name(object) {
                    let (api, local_ty) = match ty_name.rsplit_once(':') {
                        Some((m, t)) => (ModuleApi::resolve_route(self.external_apis, m)?, t),
                        None => (&self.own_api, ty_name.as_str()),
                    };
                    let key = (local_ty.to_string(), field.clone());
                    let generics = api.type_fn_generics.get(&key)?.clone();
                    let param_types = api
                        .type_fn_param_types
                        .get(&key)
                        .cloned()
                        .unwrap_or_default();
                    return Some(GenericCallInfo {
                        display_name: format!("{ty_name}.{field}"),
                        generics,
                        param_types,
                        inferred_clone: Vec::new(),
                    });
                }
                let recv_ty = self.infer_expr_type(object)?;
                let TypeExpr::Named { path, .. } = &recv_ty else {
                    return None;
                };
                let (api, local_ty) = match path.as_slice() {
                    [t] => (&self.own_api, t.as_str()),
                    [m, t] => (ModuleApi::resolve_route(self.external_apis, m)?, t.as_str()),
                    _ => return None,
                };
                let key = (local_ty.to_string(), field.clone());
                let generics = api.typed_method_generics.get(&key)?.clone();
                let param_types = api
                    .typed_method_param_types
                    .get(&key)
                    .cloned()
                    .unwrap_or_default();
                Some(GenericCallInfo {
                    display_name: format!("{local_ty}.{field}"),
                    generics,
                    param_types,
                    inferred_clone: Vec::new(),
                })
            }
            _ => None,
        }
    }

    fn lookup_type_generics(&self, path: &[String]) -> Vec<String> {
        match path {
            [name] => self
                .own_api
                .struct_generics
                .get(name)
                .cloned()
                .unwrap_or_default(),
            [module, name] => ModuleApi::resolve_route(self.external_apis, module)
                .and_then(|api| api.struct_generics.get(name))
                .cloned()
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn is_any_flag_type(&self, ty: &TypeExpr) -> bool {
        let TypeExpr::Named { path, args, .. } = ty else {
            return false;
        };
        if !args.is_empty() {
            return false;
        }
        match path.as_slice() {
            [name] => self.own_api.any_types.contains(name),
            [module, name] => ModuleApi::resolve_route(self.external_apis, module)
                .is_some_and(|api| api.any_types.contains(name)),
            _ => false,
        }
    }

    fn infer_struct_constructor_type(
        &self,
        path: Vec<String>,
        api: &ModuleApi,
        type_name: &str,
        args: &[CallArg],
        span: Span,
    ) -> TypeExpr {
        let generics = api
            .struct_generics
            .get(type_name)
            .cloned()
            .unwrap_or_default();
        if generics.is_empty() {
            return TypeExpr::Named {
                path,
                args: vec![],
                span,
            };
        }
        let generic_names: HashSet<&str> =
            generics.iter().map(|g| split_generic_param(g).0).collect();
        let field_names = api.field_names.get(type_name);
        let field_map = api.struct_fields.get(type_name);
        let mut bindings = HashMap::new();
        if let Some(fmap) = field_map {
            for (idx, arg) in args.iter().enumerate() {
                let fname = arg
                    .name
                    .as_deref()
                    .or_else(|| field_names.and_then(|fs| fs.get(idx)).map(String::as_str));
                if let Some(fname) = fname
                    && let Some(fty) = fmap.get(fname)
                    && let Some(aty) = self.infer_expr_type(&arg.value)
                {
                    unify_type_args(fty, &aty, &generic_names, &mut bindings);
                }
            }
        }
        let type_args = generics
            .iter()
            .filter_map(|g| bindings.get(split_generic_param(g).0).cloned())
            .collect::<Vec<_>>();
        let final_args = if type_args.len() == generics.len() {
            type_args
        } else {
            Vec::new()
        };
        TypeExpr::Named {
            path,
            args: final_args,
            span,
        }
    }

    fn infer_enum_variant_type(
        &self,
        ty_name: &str,
        variant: &str,
        args: &[CallArg],
        span: Span,
    ) -> TypeExpr {
        let (path, api_opt, local_name) = match ty_name.rsplit_once(':') {
            Some((m, t)) => (
                vec![m.to_string(), t.to_string()],
                ModuleApi::resolve_route(self.external_apis, m),
                t,
            ),
            None => (vec![ty_name.to_string()], Some(&self.own_api), ty_name),
        };
        let Some(api) = api_opt else {
            return TypeExpr::Named {
                path,
                args: vec![],
                span,
            };
        };
        let generics = api
            .struct_generics
            .get(local_name)
            .cloned()
            .unwrap_or_default();
        if generics.is_empty() {
            return TypeExpr::Named {
                path,
                args: vec![],
                span,
            };
        }
        let generic_names: HashSet<&str> =
            generics.iter().map(|g| split_generic_param(g).0).collect();
        let mut bindings = HashMap::new();
        if let Some(vtys) = api
            .enum_variants
            .get(local_name)
            .and_then(|vs| vs.get(variant))
        {
            for (fty, arg) in vtys.iter().zip(args.iter()) {
                if let Some(aty) = self.infer_expr_type(&arg.value) {
                    unify_type_args(fty, &aty, &generic_names, &mut bindings);
                }
            }
        }
        let type_args = generics
            .iter()
            .filter_map(|g| bindings.get(split_generic_param(g).0).cloned())
            .collect::<Vec<_>>();
        let final_args = if type_args.len() == generics.len() {
            type_args
        } else {
            Vec::new()
        };
        TypeExpr::Named {
            path,
            args: final_args,
            span,
        }
    }

    fn substitute_call_return(
        &self,
        callee: &Expr,
        args: &[CallArg],
        ret_ty: TypeExpr,
    ) -> TypeExpr {
        let mut bindings = HashMap::new();
        if let Expr::Field { object, .. } = callee
            && let Some(TypeExpr::Named {
                path,
                args: recv_args,
                ..
            }) = self.infer_expr_type(object)
            && !recv_args.is_empty()
        {
            let owner_generics = self.lookup_type_generics(&path);
            for (g, actual) in owner_generics.iter().zip(recv_args.iter()) {
                bindings.insert(split_generic_param(g).0.to_string(), actual.clone());
            }
        }
        if let Some(call_info) = self.resolve_generic_call_info(callee)
            && !call_info.generics.is_empty()
        {
            let generic_names: HashSet<&str> = call_info
                .generics
                .iter()
                .map(|g| split_generic_param(g).0)
                .collect();
            for (pt, arg) in call_info.param_types.iter().zip(args.iter()) {
                if let (Some(pt), Some(at)) = (pt, self.infer_expr_type(&arg.value)) {
                    unify_type_args(pt, &at, &generic_names, &mut bindings);
                }
            }
        }
        substitute_type(&ret_ty, &bindings)
    }

    fn infer_expr_type(&self, expr: &Expr) -> Option<TypeExpr> {
        let sp = expr.span();
        match expr {
            Expr::Int(_, _) => Some(named_ty("int", sp)),
            Expr::Float(_, _) => Some(named_ty("float", sp)),
            Expr::Bool(_, _) => Some(named_ty("bool", sp)),
            Expr::Str(_, _) | Expr::Format(..) => Some(named_ty("str", sp)),
            Expr::Cast(_, ty) | Expr::UnitWrap(ty, ..) => Some(named_ty(ty, sp)),
            Expr::Convert(..)
            | Expr::Quantity { .. }
            | Expr::UnitNumber(..)
            | Expr::UnitRaw(..) => Some(named_ty("f64", sp)),
            Expr::Embed(_, _) => Some(TypeExpr::Named {
                path: vec!["List".to_string()],
                args: vec![named_ty("U8", sp)],
                span: sp,
            }),
            Expr::Range { .. } => Some(named_ty("int", sp)),
            Expr::Object { head, .. } => self.infer_expr_type(head),
            Expr::List(items, _) => {
                let inner = items.iter().find_map(|i| self.infer_expr_type(i));
                Some(TypeExpr::Named {
                    path: vec!["List".to_string()],
                    args: inner.into_iter().collect(),
                    span: sp,
                })
            }
            Expr::Map(pairs, _) => {
                let kv = pairs
                    .iter()
                    .find_map(|(k, v)| Some((self.infer_expr_type(k)?, self.infer_expr_type(v)?)));
                Some(TypeExpr::Named {
                    path: vec!["Map".to_string()],
                    args: match kv {
                        Some((k, v)) => vec![k, v],
                        None => vec![],
                    },
                    span: sp,
                })
            }
            Expr::Ident(name, _) => {
                if name == "None" {
                    return Some(named_ty("None", sp));
                }
                if let Some(ty) = self.lookup(name).and_then(|v| v.ty.clone()) {
                    return Some(ty);
                }
                if let Some(ty) = self.own_api.const_types.get(name) {
                    return Some(ty.clone());
                }
                if self.own_api.empty_structs.contains(name) {
                    return Some(named_ty(name, sp));
                }
                self.own_api.function_value_type(name, sp)
            }
            Expr::ModuleAccess { module, member, .. } => {
                let api = self.external_apis.get(module)?;
                if let Some(ty) = api.const_types.get(member) {
                    return Some(ty.clone());
                }
                if api.empty_structs.contains(member) {
                    return Some(TypeExpr::Named {
                        path: vec![module.clone(), member.clone()],
                        args: vec![],
                        span: sp,
                    });
                }
                api.function_value_type(member, sp)
                    .map(|ty| api.qualify_fn_type(&ty, module, member))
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
            Expr::Unary { op, expr, .. } => match op {
                UnaryOp::Not => Some(named_ty("bool", sp)),
                UnaryOp::Neg => self
                    .infer_expr_type(expr)
                    .or_else(|| Some(named_ty("int", sp))),
            },
            Expr::Binary {
                op, left, right, ..
            } => match op {
                BinaryOp::Eq
                | BinaryOp::Ne
                | BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge
                | BinaryOp::In
                | BinaryOp::NotIn
                | BinaryOp::And
                | BinaryOp::Or => Some(named_ty("bool", sp)),
                BinaryOp::Add => {
                    let lt = self.infer_expr_type(left);
                    let rt = self.infer_expr_type(right);
                    if lt.as_ref().is_some_and(is_str_type) || rt.as_ref().is_some_and(is_str_type)
                    {
                        Some(named_ty("str", sp))
                    } else {
                        lt.or(rt)
                    }
                }
                _ => self
                    .infer_expr_type(left)
                    .or_else(|| self.infer_expr_type(right)),
            },
            Expr::Field { object, field, .. } => {
                if let Some(ty_name) = self.as_type_path_name(object)
                    && self.is_enum_variant(&ty_name, field)
                {
                    return Some(self.infer_enum_variant_type(&ty_name, field, &[], sp));
                }
                if let Expr::Ident(type_name, _) = object.as_ref()
                    && self.lookup(type_name).is_none()
                    && self.own_api.any_types.contains(type_name)
                {
                    return Some(named_ty(type_name, sp));
                }
                if let Expr::ModuleAccess { module, member, .. } = object.as_ref()
                    && self
                        .external_apis
                        .get(module)
                        .is_some_and(|api| api.any_types.contains(member))
                {
                    return Some(TypeExpr::Named {
                        path: vec![module.clone(), member.clone()],
                        args: vec![],
                        span: sp,
                    });
                }
                let obj_ty = self.infer_expr_type(object)?;
                self.lookup_struct_field_type(&obj_ty, field)
            }
            Expr::Index { object, index, .. } => {
                self.infer_expr_type(object)?.sequence_index_type(index, sp)
            }
            Expr::Try { expr, .. } => {
                let inner = self.infer_expr_type(expr)?;
                unwrap_result_or_optional(&inner)
            }
            Expr::OrElse { expr, fallback, .. } => self
                .infer_expr_type(expr)
                .and_then(|t| unwrap_result_or_optional(&t))
                .or_else(|| self.infer_expr_type(fallback)),
            Expr::OrMatch { expr, arms, .. } => self
                .infer_expr_type(expr)
                .and_then(|t| unwrap_result_or_optional(&t))
                .or_else(|| {
                    arms.first().and_then(|a| match &a.body {
                        MatchBody::Expr(e) => self.infer_expr_type(e),
                        MatchBody::Block(_) => None,
                    })
                }),
            Expr::ForeignBlock { ret, .. } => ret.clone(),
            Expr::Call { callee, args, .. } => {
                if let Expr::Ident(name, _) = callee.as_ref() {
                    if is_primitive_type_name(name) {
                        return Some(named_ty(name, sp));
                    }
                    if name == "len" {
                        return Some(named_ty("int", sp));
                    }
                    if name == "Some" && args.len() == 1 {
                        return self.infer_expr_type(&args[0].value).map(|inner| {
                            TypeExpr::Optional {
                                inner: Box::new(inner),
                                span: sp,
                            }
                        });
                    }
                    if name == "Ok" && args.len() == 1 {
                        return self
                            .infer_expr_type(&args[0].value)
                            .map(|ok_ty| TypeExpr::Named {
                                path: vec!["Result".to_string()],
                                args: vec![ok_ty, named_ty(UNKNOWN_TYPE_SENTINEL, sp)],
                                span: sp,
                            });
                    }
                    if name == "Err" && args.len() == 1 {
                        return self.infer_expr_type(&args[0].value).map(|err_ty| {
                            TypeExpr::Named {
                                path: vec!["Result".to_string()],
                                args: vec![named_ty(UNKNOWN_TYPE_SENTINEL, sp), err_ty],
                                span: sp,
                            }
                        });
                    }
                    if self.own_api.empty_structs.contains(name)
                        || self.own_api.newtypes.contains(name)
                    {
                        return Some(named_ty(name, sp));
                    }
                    if self.own_api.structs.contains(name) {
                        return Some(self.infer_struct_constructor_type(
                            vec![name.clone()],
                            &self.own_api,
                            name,
                            args,
                            sp,
                        ));
                    }
                }
                if let Expr::ModuleAccess { module, member, .. } = callee.as_ref()
                    && let Some(api) = self.external_apis.get(module)
                {
                    if api.empty_structs.contains(member) || api.newtypes.contains(member) {
                        return Some(TypeExpr::Named {
                            path: vec![module.clone(), member.clone()],
                            args: vec![],
                            span: sp,
                        });
                    }
                    if api.structs.contains(member) {
                        return Some(self.infer_struct_constructor_type(
                            vec![module.clone(), member.clone()],
                            api,
                            member,
                            args,
                            sp,
                        ));
                    }
                }
                if let Expr::Field { object, field, .. } = callee.as_ref()
                    && let Some(ty_name) = self.as_type_path_name(object)
                {
                    if let Some(sig) = self.lookup_typed_method(&ty_name, field)
                        && let Some(ret) = sig.ret
                    {
                        return Some(self.substitute_call_return(callee, args, ret.ty));
                    }
                    if self.is_enum_variant(&ty_name, field) {
                        return Some(self.infer_enum_variant_type(&ty_name, field, args, sp));
                    }
                }
                if let Some(ret) = self.lookup_call_return(callee) {
                    return Some(self.substitute_call_return(callee, args, ret.ty));
                }
                // A callback can itself return a function or a record containing one.
                self.own_api.callback_return(self.infer_expr_type(callee)?)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.infer_match_expr_type(scrutinee.as_deref(), arms),
            Expr::If {
                branches,
                else_body,
                span,
            } => {
                let mut saw_none = false;
                let mut found: Option<TypeExpr> = None;
                let mut negated_none: Vec<crate::errors_opt::SmartCastTarget> = Vec::new();
                for (cond, body) in branches {
                    let mut active = negated_none.clone();
                    active.extend(crate::errors_opt::extract_not_none_targets(cond));
                    if let Some(Stmt::Expr { expr, .. }) = body.last() {
                        if crate::errors_opt::is_none_literal(expr) {
                            saw_none = true;
                        } else if let Some(t) = self.infer_if_tail_type(expr, &active)
                            && found.is_none()
                        {
                            found = Some(t);
                        }
                    }
                    negated_none.extend(crate::errors_opt::extract_is_none_targets(cond));
                }
                if let Some(Stmt::Expr { expr, .. }) = else_body.last() {
                    if crate::errors_opt::is_none_literal(expr) {
                        saw_none = true;
                    } else if let Some(t) = self.infer_if_tail_type(expr, &negated_none)
                        && found.is_none()
                    {
                        found = Some(t);
                    }
                }
                match (found, saw_none) {
                    (Some(t), true) if crate::errors_opt::is_optional_type(&t).is_none() => {
                        Some(TypeExpr::Optional {
                            inner: Box::new(t),
                            span: *span,
                        })
                    }
                    (Some(t), _) => Some(t),
                    _ => None,
                }
            }
        }
    }

    fn infer_if_tail_type(
        &self,
        expr: &Expr,
        narrowed: &[crate::errors_opt::SmartCastTarget],
    ) -> Option<TypeExpr> {
        let ty = self.infer_expr_type(expr)?;
        if let Some(target) = crate::errors_opt::SmartCastTarget::from_expr(expr)
            && narrowed.contains(&target)
            && let Some(inner) = crate::errors_opt::is_optional_type(&ty)
        {
            return Some(inner.clone());
        }
        Some(ty)
    }

    fn lookup_struct_field_type(&self, obj_ty: &TypeExpr, field: &str) -> Option<TypeExpr> {
        let TypeExpr::Named { path, args, .. } = obj_ty else {
            return None;
        };
        if path.len() == 1 {
            if let Some(ty) = self.own_api.field_type(None, &path[0], args, field) {
                return Some(ty);
            }
            for (m, api) in self.external_apis {
                if let Some(ty) = api.field_type(Some(m), &path[0], args, field) {
                    return Some(ty);
                }
            }
        } else if path.len() >= 2 {
            let api = ModuleApi::resolve_route(self.external_apis, &path[0])?;
            return api.field_type(Some(&path[0]), &path[1], args, field);
        }
        None
    }

    fn infer_iter_types(
        &self,
        iter: &Expr,
        has_second: bool,
    ) -> (Option<TypeExpr>, Option<TypeExpr>) {
        let Some(ty) = self.infer_expr_type(iter) else {
            return if has_second {
                (Some(named_ty("Int", iter.span())), None)
            } else {
                (None, None)
            };
        };
        if let TypeExpr::Named { path, args, .. } = ty
            && path.len() == 1
        {
            if path[0] == "Map" || path[0] == "map" {
                let k = args.first().cloned();
                let v = args.get(1).cloned();
                return if has_second { (k, v) } else { (k, None) };
            }
            if path[0] == "List" || path[0] == "list" {
                let elem = args.into_iter().next();
                return if has_second {
                    (Some(named_ty("Int", iter.span())), elem)
                } else {
                    (elem, None)
                };
            }
        }
        if has_second {
            (Some(named_ty("Int", iter.span())), None)
        } else {
            (None, None)
        }
    }

    fn mark_mut_binding_name(&mut self, name: &str) {
        for frame in self.mut_match_frames.iter_mut().rev() {
            if frame.active_bindings.contains(name) {
                frame.mutated = true;
                return;
            }
        }
    }

    fn mark_mut_binding_expr(&mut self, expr: &Expr) {
        if let Some(root) = root_ident(expr) {
            self.mark_mut_binding_name(root);
        }
    }

    fn is_place_field_expr(&self, object: &Expr, field: &str) -> bool {
        if let Some(ty_name) = self.as_type_path_name(object)
            && self.is_enum_variant(&ty_name, field)
        {
            return false;
        }
        true
    }

    fn match_mode_for_scrutinee(&self, scrutinee: &Expr, scrut_ty: Option<&TypeExpr>) -> MatchMode {
        match scrutinee {
            Expr::Attach {
                kind: AttachKind::Take | AttachKind::Copy | AttachKind::Drop,
                ..
            } => MatchMode::Take,
            Expr::Attach {
                kind: AttachKind::Mut,
                ..
            } => MatchMode::Mut,
            Expr::Attach {
                kind: AttachKind::Read,
                ..
            } => MatchMode::Read,
            Expr::Ident(name, _) if name != "None" && self.lookup(name).is_some() => {
                if scrut_ty.is_some_and(|t| self.copies(t)) {
                    MatchMode::Take
                } else {
                    MatchMode::Read
                }
            }
            Expr::Field {
                object,
                field,
                inferred_variant: false,
                ..
            } if self.is_place_field_expr(object, field) => {
                if scrut_ty.is_some_and(|t| self.copies(t)) {
                    MatchMode::Take
                } else {
                    MatchMode::Read
                }
            }
            Expr::Index { .. } => {
                if scrut_ty.is_some_and(|t| self.copies(t)) {
                    MatchMode::Take
                } else {
                    MatchMode::Read
                }
            }
            Expr::Call { callee, .. } => {
                match self.lookup_call_return(callee).and_then(|r| r.attach) {
                    Some(AttachKind::Read) => MatchMode::Read,
                    Some(AttachKind::Mut) => MatchMode::Mut,
                    _ => MatchMode::Take,
                }
            }
            _ => MatchMode::Take,
        }
    }

    fn check_match(
        &mut self,
        scrutinee: Option<&Expr>,
        arms: &[MatchArm],
        is_expr: bool,
    ) -> Result<(), PhosError> {
        let (scrut_ty, mode, mut_span) = if let Some(e) = scrutinee {
            self.check_expr(e)?;
            let ty = self.infer_expr_type(e);
            let mode = self.match_mode_for_scrutinee(e, ty.as_ref());
            let mut_span = match e {
                Expr::Attach {
                    kind: AttachKind::Mut,
                    span,
                    ..
                } => Some(*span),
                _ => None,
            };
            (ty, mode, mut_span)
        } else {
            (None, MatchMode::Take, None)
        };

        if mut_span.is_some() {
            self.mut_match_frames.push(MutMatchFrame {
                active_bindings: HashSet::new(),
                mutated: false,
            });
        }

        for arm in arms {
            self.push_scope();
            if let Pattern::Condition(cond) = &arm.pattern {
                self.check_expr(cond)?;
            }
            let mut bound_names = Vec::new();
            self.bind_pattern(&arm.pattern, scrut_ty.as_ref(), mode, &mut bound_names);
            if mut_span.is_some()
                && let Some(frame) = self.mut_match_frames.last_mut()
            {
                frame.active_bindings = bound_names.into_iter().collect();
            }
            match &arm.body {
                MatchBody::Expr(e) => {
                    self.check_expr(e)?;
                    if is_expr && mut_span.is_some() {
                        self.mark_forwarded_mut_result(e);
                    }
                }
                MatchBody::Block(stmts) => {
                    for (idx, s) in stmts.iter().enumerate() {
                        self.check_stmt(s)?;
                        if is_expr
                            && mut_span.is_some()
                            && idx + 1 == stmts.len()
                            && let Stmt::Expr { expr, .. } = s
                        {
                            self.mark_forwarded_mut_result(expr);
                        }
                    }
                }
            }
            if mut_span.is_some()
                && let Some(frame) = self.mut_match_frames.last_mut()
            {
                frame.active_bindings.clear();
            }
            self.pop_scope();
        }

        if let Some(span) = mut_span
            && let Some(frame) = self.mut_match_frames.pop()
            && !frame.mutated
        {
            self.warnings.push(PhosWarning {
                file: self.file.to_string(),
                span,
                message:
                    "Dieses `match` nutzt `!mut`, verändert aber in keinem Zweig eine Bindung."
                        .to_string(),
                hint: Some(
                    "Nutze ein normales `match` ohne `!mut`, wenn nur lesend auf die Werte zugegriffen wird."
                        .to_string(),
                ),
            });
        }
        Ok(())
    }

    fn mark_forwarded_mut_result(&mut self, expr: &Expr) {
        match expr {
            Expr::Ident(n, _)
                if self.lookup(n).is_some_and(|v| {
                    v.access == VarAccess::BorrowMut
                        && v.ty.as_ref().is_none_or(|t| !self.copies(t))
                }) =>
            {
                self.mark_mut_binding_name(n);
            }
            Expr::Attach {
                expr: inner,
                kind: AttachKind::Mut,
                ..
            } => self.mark_mut_binding_expr(inner),
            _ => {}
        }
    }

    fn resolve_variant_field_types(
        &self,
        scrut_ty: Option<&TypeExpr>,
        path: &[String],
    ) -> Vec<Option<TypeExpr>> {
        let variant_name = path.last().map(|s| s.as_str()).unwrap_or("");
        match (variant_name, scrut_ty) {
            ("Some", Some(TypeExpr::Optional { inner, .. })) => vec![Some((**inner).clone())],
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
                let (api, module, owner) = match tp.as_slice() {
                    [name] => (&self.own_api, None, name),
                    [module, name] => {
                        let Some(api) = ModuleApi::resolve_route(self.external_apis, module) else {
                            return Vec::new();
                        };
                        (api, Some(module), name)
                    }
                    _ => return Vec::new(),
                };
                let bindings = api
                    .struct_generics
                    .get(owner)
                    .into_iter()
                    .flatten()
                    .zip(args)
                    .map(|(g, arg)| (split_generic_param(g).0.to_owned(), arg.clone()))
                    .collect();
                api.enum_variants
                    .get(owner)
                    .and_then(|variants| variants.get(variant_name))
                    .into_iter()
                    .flatten()
                    .map(|ty| {
                        let qualified = match module {
                            Some(m) => api.qualify_field_type(ty, m, owner),
                            None => ty.clone(),
                        };
                        Some(substitute_type(&qualified, &bindings))
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn collect_pattern_bindings(
        &self,
        pat: &Pattern,
        scrut_ty: Option<&TypeExpr>,
        shorthand: bool,
        mode: MatchMode,
        out: &mut Vec<(String, VarInfo)>,
    ) {
        match pat {
            Pattern::Ident(name, _) => {
                let bound_ty = scrut_ty.map(|t| match t {
                    TypeExpr::Optional { inner, .. }
                        if shorthand && !matches!(inner.as_ref(), TypeExpr::Optional { .. }) =>
                    {
                        (**inner).clone()
                    }
                    other => other.clone(),
                });
                let access = match mode {
                    MatchMode::Take => VarAccess::Owned,
                    MatchMode::Mut => VarAccess::BorrowMut,
                    MatchMode::Read => {
                        if bound_ty.as_ref().is_some_and(|t| self.copies(t)) {
                            VarAccess::Owned
                        } else {
                            VarAccess::BorrowRead
                        }
                    }
                };
                out.push((
                    name.clone(),
                    VarInfo {
                        ty: bound_ty,
                        access,
                        is_const_gross: is_all_caps_const(name),
                        is_self: false,
                        from_self: false,
                    },
                ));
            }
            Pattern::Variant { path, bindings, .. } => {
                let field_tys = self.resolve_variant_field_types(scrut_ty, path);
                for (idx, b) in bindings.iter().enumerate() {
                    let fty = field_tys.get(idx).and_then(|t| t.as_ref());
                    self.collect_pattern_bindings(b, fty, false, mode, out);
                }
            }
            _ => {}
        }
    }

    fn bind_pattern(
        &mut self,
        pat: &Pattern,
        scrut_ty: Option<&TypeExpr>,
        mode: MatchMode,
        bound_names: &mut Vec<String>,
    ) {
        let mut entries = Vec::new();
        self.collect_pattern_bindings(pat, scrut_ty, true, mode, &mut entries);
        for (name, info) in entries {
            bound_names.push(name.clone());
            self.declare(&name, info);
        }
    }

    fn infer_match_expr_type(
        &self,
        scrutinee: Option<&Expr>,
        arms: &[MatchArm],
    ) -> Option<TypeExpr> {
        let scrut_ty = scrutinee.and_then(|e| self.infer_expr_type(e));
        let mode = scrutinee
            .map(|e| self.match_mode_for_scrutinee(e, scrut_ty.as_ref()))
            .unwrap_or(MatchMode::Take);
        for arm in arms {
            let mut arm_bindings = Vec::new();
            self.collect_pattern_bindings(
                &arm.pattern,
                scrut_ty.as_ref(),
                true,
                mode,
                &mut arm_bindings,
            );
            let expr = match &arm.body {
                MatchBody::Expr(e) => Some(e),
                MatchBody::Block(stmts) => match stmts.last() {
                    Some(Stmt::Expr { expr, .. }) => Some(expr),
                    _ => None,
                },
            };
            if let Some(e) = expr {
                if let Expr::Ident(n, _) = e
                    && let Some((_, info)) = arm_bindings.iter().find(|(bn, _)| bn == n)
                    && info.ty.is_some()
                {
                    return info.ty.clone();
                }
                if let Some(t) = self.infer_expr_type(e) {
                    return Some(t);
                }
            }
        }
        None
    }

    fn match_expr_result_access(&self, scrutinee: Option<&Expr>, arms: &[MatchArm]) -> VarAccess {
        let scrut_ty = scrutinee.and_then(|e| self.infer_expr_type(e));
        let mode = scrutinee
            .map(|e| self.match_mode_for_scrutinee(e, scrut_ty.as_ref()))
            .unwrap_or(MatchMode::Take);
        let mut saw_any = false;
        let mut all_mut = true;
        let mut all_borrow = true;
        for arm in arms {
            let mut arm_bindings = Vec::new();
            self.collect_pattern_bindings(
                &arm.pattern,
                scrut_ty.as_ref(),
                true,
                mode,
                &mut arm_bindings,
            );
            let expr = match &arm.body {
                MatchBody::Expr(e) => Some(e),
                MatchBody::Block(stmts) => match stmts.last() {
                    Some(Stmt::Expr { expr, .. }) => Some(expr),
                    _ => None,
                },
            };
            let Some(e) = expr else { continue };
            saw_any = true;
            let acc = self.arm_expr_result_access(e, &arm_bindings);
            if acc != VarAccess::BorrowMut {
                all_mut = false;
            }
            if acc == VarAccess::Owned {
                all_borrow = false;
            }
        }
        if !saw_any {
            VarAccess::Owned
        } else if all_mut {
            VarAccess::BorrowMut
        } else if all_borrow {
            VarAccess::BorrowRead
        } else {
            VarAccess::Owned
        }
    }

    fn arm_expr_result_access(&self, expr: &Expr, arm_bindings: &[(String, VarInfo)]) -> VarAccess {
        match expr {
            Expr::Attach {
                kind: AttachKind::Take | AttachKind::Copy,
                ..
            } => VarAccess::Owned,
            Expr::Attach {
                kind: AttachKind::Read,
                ..
            } => VarAccess::BorrowRead,
            Expr::Attach {
                kind: AttachKind::Mut,
                ..
            } => VarAccess::BorrowMut,
            Expr::Ident(name, _) if name != "None" => {
                if let Some((_, info)) = arm_bindings.iter().find(|(bn, _)| bn == name) {
                    if info.ty.as_ref().is_some_and(|t| self.copies(t)) {
                        return VarAccess::Owned;
                    }
                    return info.access;
                }
                if let Some(info) = self.lookup(name) {
                    if info.ty.as_ref().is_some_and(|t| self.copies(t)) {
                        return VarAccess::Owned;
                    }
                    return match info.access {
                        VarAccess::BorrowMut => VarAccess::BorrowRead,
                        VarAccess::BorrowRead | VarAccess::Owned => VarAccess::BorrowRead,
                    };
                }
                VarAccess::Owned
            }
            Expr::Field {
                object,
                field,
                inferred_variant: false,
                ..
            } if self.is_place_field_expr(object, field) => {
                if let Some(root) = root_ident(object)
                    && let Some((_, info)) = arm_bindings.iter().find(|(bn, _)| bn == root)
                    && info.access == VarAccess::Owned
                {
                    return VarAccess::Owned;
                }
                if self.infer_expr_type(expr).is_some_and(|t| self.copies(&t)) {
                    VarAccess::Owned
                } else {
                    VarAccess::BorrowRead
                }
            }
            Expr::Call { callee, .. } => {
                match self.lookup_call_return(callee).and_then(|r| r.attach) {
                    Some(AttachKind::Read) => VarAccess::BorrowRead,
                    Some(AttachKind::Mut) => VarAccess::BorrowMut,
                    _ => VarAccess::Owned,
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.match_expr_result_access(scrutinee.as_deref(), arms),
            _ => VarAccess::Owned,
        }
    }
}

pub(crate) fn substitute_type_args(
    ty: &TypeExpr,
    generics: &[String],
    args: &[TypeExpr],
) -> TypeExpr {
    if generics.is_empty() || args.is_empty() {
        return ty.clone();
    }
    match ty {
        TypeExpr::Named {
            path,
            args: inner_args,
            span,
        } => {
            if path.len() == 1
                && inner_args.is_empty()
                && let Some(idx) = generics.iter().position(|g| g == &path[0])
                && let Some(rep) = args.get(idx)
            {
                return rep.clone();
            }
            TypeExpr::Named {
                path: path.clone(),
                args: inner_args
                    .iter()
                    .map(|a| substitute_type_args(a, generics, args))
                    .collect(),
                span: *span,
            }
        }
        TypeExpr::Optional { inner, span } => TypeExpr::Optional {
            inner: Box::new(substitute_type_args(inner, generics, args)),
            span: *span,
        },
        TypeExpr::FnType { params, ret, span } => TypeExpr::FnType {
            params: params
                .iter()
                .map(|p| substitute_type_args(p, generics, args))
                .collect(),
            ret: ret
                .as_ref()
                .map(|r| Box::new(substitute_type_args(r, generics, args))),
            span: *span,
        },
    }
}

fn is_builtin_mutating_method(field: &str) -> bool {
    matches!(
        field,
        "append"
            | "push"
            | "clear"
            | "pop"
            | "insert"
            | "remove"
            | "push_str"
            | "extend"
            | "sort"
            | "reverse"
            | "truncate"
            | "swap"
            | "retain"
            | "drain"
    )
}

struct GenericCallInfo {
    display_name: String,
    generics: Vec<String>,
    param_types: Vec<Option<TypeExpr>>,
    inferred_clone: Vec<(Option<usize>, String)>,
}

fn collect_referenced_idents(expr: &Expr, out: &mut Vec<(String, Span)>) {
    match expr {
        Expr::Ident(name, span) => out.push((name.clone(), *span)),
        Expr::Cast(e, _)
        | Expr::UnitWrap(_, e, _)
        | Expr::UnitRaw(e, _)
        | Expr::Convert(e, ..)
        | Expr::Field { object: e, .. }
        | Expr::Unary { expr: e, .. }
        | Expr::Try { expr: e, .. }
        | Expr::Attach { expr: e, .. } => collect_referenced_idents(e, out),
        Expr::Index {
            object: a,
            index: b,
            ..
        }
        | Expr::Range {
            start: a, end: b, ..
        }
        | Expr::Binary {
            left: a, right: b, ..
        }
        | Expr::OrElse {
            expr: a,
            fallback: b,
            ..
        } => {
            collect_referenced_idents(a, out);
            collect_referenced_idents(b, out);
        }
        Expr::Call { callee, args, .. } => {
            collect_referenced_idents(callee, out);
            for arg in args {
                collect_referenced_idents(&arg.value, out);
            }
        }
        Expr::Format(items, _) | Expr::List(items, _) => {
            for item in items {
                collect_referenced_idents(item, out);
            }
        }
        Expr::Map(pairs, _) => {
            for (k, v) in pairs {
                collect_referenced_idents(k, out);
                collect_referenced_idents(v, out);
            }
        }
        Expr::Int(..)
        | Expr::Float(..)
        | Expr::Str(..)
        | Expr::Bool(..)
        | Expr::ModuleAccess { .. }
        | Expr::Quantity { .. }
        | Expr::UnitNumber(..)
        | Expr::Embed(..)
        | Expr::Object { .. }
        | Expr::OrMatch { .. }
        | Expr::If { .. }
        | Expr::Match { .. }
        | Expr::ForeignBlock { .. } => {}
    }
}

fn root_ident(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Ident(name, _) => Some(name.as_str()),
        Expr::Field { object, .. } | Expr::Index { object, .. } => root_ident(object),
        _ => None,
    }
}

fn named_ty(name: &str, span: Span) -> TypeExpr {
    TypeExpr::Named {
        path: vec![name.to_string()],
        args: vec![],
        span,
    }
}

fn is_str_type(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { path, args, .. } if path.len() == 1 && args.is_empty() && matches!(path[0].as_str(),"str"|"Str"))
}

fn is_list_type(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { path, .. } if path.len() == 1 && (path[0] == "List" || path[0] == "list"))
}

fn unwrap_result_or_optional(ty: &TypeExpr) -> Option<TypeExpr> {
    match ty {
        TypeExpr::Optional { inner, .. } => Some((**inner).clone()),
        TypeExpr::Named { path, args, .. } if path.len() == 1 && path[0] == "Result" => {
            args.first().cloned()
        }
        _ => None,
    }
}

fn attach_label(kind: AttachKind) -> &'static str {
    match kind {
        AttachKind::Read => "read",
        AttachKind::Mut => "mut",
        AttachKind::Take => "take",
        AttachKind::Copy => "copy",
        AttachKind::Drop => "drop",
        AttachKind::Pub => "pub",
        AttachKind::Sub => "sub",
    }
}
