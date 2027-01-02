use crate::mutation::{collect_mutated_roots, collect_mutated_roots_expr, root_ident};
use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::span::{PhosError, Span};

pub use crate::types::*;

#[path = "constant_float.rs"]
mod constant_float;
#[path = "constant_fraction.rs"]
mod constant_fraction;

#[path = "wide.rs"]
mod wide;

impl MethodOrigin {
    fn describe(&self) -> String {
        match self {
            MethodOrigin::Inherent { defining_mod } => {
                format!("aus Modul `{defining_mod}`")
            }
            MethodOrigin::Extension { ext_mod, .. } => {
                format!("Erweiterung aus Modul `{ext_mod}`")
            }
        }
    }
}

/// Extension trait specification emitted by `codegen.rs` for foreign methods in a module.
#[derive(Debug, Clone)]
pub struct ExtensionTraitSpec {
    pub trait_name: String,
    pub target_rust_path: String,
    pub fn_indices: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct CheckedModuleOutput {
    pub program: Program,
    pub type_info: ModuleTypeInfo,
    pub ext_traits: Vec<ExtensionTraitSpec>,
    pub ext_fn_indices: HashSet<usize>,
}

pub fn check_module(
    mod_name: &str,
    program: &Program,
    hl_file: &str,
    dep_infos: &HashMap<String, ModuleTypeInfo>,
    std_names: &HashSet<String>,
) -> Result<CheckedModuleOutput, PhosError> {
    let _timing = crate::timings::span("type-analysis");
    let mut prog = program.clone();

    // 1. Validate PascalCase on all TypeExpr occurrences across the module.
    validate_all_type_exprs(&prog, hl_file)?;

    let mut info = ModuleTypeInfo {
        mod_name: mod_name.to_string(),
        ..Default::default()
    };

    // Collect `from ... import ...` symbols
    for re in &prog.from_imports {
        for sym in &re.symbols {
            info.imported_symbols.insert(
                sym.local_name().to_owned(),
                (prog.symbol_module(re).to_owned(), sym.name.clone()),
            );
        }
    }

    let drop_types = crate::copyability::collect_drop_types(&prog);

    // 2. Register local type definitions & evaluate `any` flags/presets.
    for item in &prog.items {
        match item {
            Item::Const(_) => {}
            Item::Unit(u) => {
                if !drop_types.contains(&u.name) {
                    info.copy_types.insert(u.name.clone());
                }
            }
            Item::Alias(name, ty) => {
                if is_type_copy(ty, &info, dep_infos) {
                    info.copy_types.insert(name.clone());
                }
            }
            Item::TypeAll(s) => {
                if info.defined_types.contains_key(&s.name) {
                    return Err(PhosError::new(
                        hl_file,
                        s.span,
                        format!(
                            "Typ `{}` ist in Modul `{mod_name}` mehrfach definiert.",
                            s.name
                        ),
                    ));
                }
                if s.is_empty && !drop_types.contains(&s.name) {
                    info.copy_types.insert(s.name.clone());
                }
                let fields = s
                    .fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.clone()))
                    .collect();
                info.defined_types.insert(
                    s.name.clone(),
                    TypeKindInfo::All {
                        is_empty: s.is_empty,
                        fields,
                        where_clauses: s.where_clauses.clone(),
                    },
                );
            }
            Item::TypeOne(e) => {
                if info.defined_types.contains_key(&e.name) {
                    return Err(PhosError::new(
                        hl_file,
                        e.span,
                        format!(
                            "Typ `{}` ist in Modul `{mod_name}` mehrfach definiert.",
                            e.name
                        ),
                    ));
                }
                let variants = e
                    .variants
                    .iter()
                    .map(|v| {
                        let vfields = v
                            .fields
                            .iter()
                            .map(|f| (f.name.clone(), f.ty.clone()))
                            .collect();
                        (v.name.clone(), vfields)
                    })
                    .collect();
                info.defined_types
                    .insert(e.name.clone(), TypeKindInfo::One { variants });
            }
            Item::TypeAny(a) => {
                if info.defined_types.contains_key(&a.name) {
                    return Err(PhosError::new(
                        hl_file,
                        a.span,
                        format!(
                            "Typ `{}` ist in Modul `{mod_name}` mehrfach definiert.",
                            a.name
                        ),
                    ));
                }
                let mut flag_bits: HashMap<String, u64> = HashMap::new();
                for (idx, fl) in a.flags.iter().enumerate() {
                    if flag_bits.contains_key(&fl.name) {
                        return Err(PhosError::new(
                            hl_file,
                            fl.span,
                            format!("Flag `{}` in `{}` ist doppelt definiert.", fl.name, a.name),
                        ));
                    }
                    flag_bits.insert(fl.name.clone(), 1u64 << idx);
                }
                for pr in &a.presets {
                    if flag_bits.contains_key(&pr.name) {
                        return Err(PhosError::new(
                            hl_file,
                            pr.span,
                            format!(
                                "Preset `{}` in `{}` kollidiert mit einem vorhandenen Flag/Preset.",
                                pr.name, a.name
                            ),
                        ));
                    }
                    let bits = eval_any_preset(&pr.expr, &flag_bits, &a.name, hl_file)?;
                    flag_bits.insert(pr.name.clone(), bits);
                }
                if !drop_types.contains(&a.name) {
                    info.copy_types.insert(a.name.clone());
                }
                info.defined_types
                    .insert(a.name.clone(), TypeKindInfo::Any { flag_bits });
            }
            Item::TypeNewtype(n) => {
                if info.defined_types.contains_key(&n.name) {
                    return Err(PhosError::new(
                        hl_file,
                        n.span,
                        format!(
                            "Typ `{}` ist in Modul `{mod_name}` mehrfach definiert.",
                            n.name
                        ),
                    ));
                }
                info.defined_types.insert(
                    n.name.clone(),
                    TypeKindInfo::Newtype {
                        base: n.base.clone(),
                        where_clause: n.where_clause.clone(),
                    },
                );
            }
            Item::Fn(f) => {
                if f.receiver.is_none() {
                    let params = f
                        .params
                        .iter()
                        .map(|p| (p.name.clone(), p.ty.clone()))
                        .collect();
                    let ret = f.ret.as_ref().map(|r| r.ty.clone());
                    info.fn_sigs.insert(
                        f.name.clone(),
                        FnSigInfo {
                            generics: f.generics.clone(),
                            params,
                            ret,
                        },
                    );
                    if f.foreign.is_none() {
                        info.pure_fns.insert(f.name.clone(), f.clone());
                    }
                }
            }
        }
    }

    // Determine which local Newtypes are Copy (fixed-point in case of Newtype over Newtype)
    loop {
        let mut added = false;
        for item in &prog.items {
            if let Item::TypeNewtype(n) = item
                && !drop_types.contains(&n.name)
                && !info.copy_types.contains(&n.name)
                && is_type_copy(&n.base, &info, dep_infos)
            {
                info.copy_types.insert(n.name.clone());
                added = true;
            }
        }
        if !added {
            break;
        }
    }

    // 3. Collect all visible methods from inherent defs (across deps) + imported extension chains.
    let mut visible_methods: HashMap<CanonicalTypeId, HashMap<String, MethodEntry>> =
        HashMap::new();

    // Inherent methods from all known dependency modules
    for (dep_mod, dep_info) in dep_infos {
        for (ty_name, methods) in &dep_info.inherent_methods {
            let entry = visible_methods
                .entry((dep_mod.clone(), ty_name.clone()))
                .or_default();
            for (mname, mentry) in methods {
                entry.insert(mname.clone(), mentry.clone());
            }
        }
    }

    // Gather directly imported modules (preserving order, deduplicated)
    let mut direct_dep_mods: Vec<(String, Span)> = Vec::new();
    let mut seen_deps: HashSet<String> = HashSet::new();
    for imp in &prog.imports {
        if imp.local_name() == "core" {
            continue;
        }
        if seen_deps.insert(imp.local_name().to_owned()) {
            direct_dep_mods.push((imp.local_name().to_owned(), imp.span));
        }
    }
    for re in &prog.from_imports {
        let module = prog.symbol_module(re);
        if seen_deps.insert(module.to_owned()) {
            direct_dep_mods.push((module.to_owned(), re.span));
        }
    }

    // Merge transitive extensions from every directly imported module, rejecting collisions!
    let mut merged_transitive_exts: HashMap<CanonicalTypeId, HashMap<String, MethodEntry>> =
        HashMap::new();
    for (dep_name, dep_span) in &direct_dep_mods {
        let Some(dep_info) = dep_infos.get(dep_name) else {
            continue;
        };
        for (canon_ty, exts) in &dep_info.transitive_extensions {
            let vis_for_ty = visible_methods.entry(canon_ty.clone()).or_default();
            let trans_for_ty = merged_transitive_exts.entry(canon_ty.clone()).or_default();
            for (mname, mentry) in exts {
                if let Some(existing) = vis_for_ty.get(mname)
                    && existing.origin != mentry.origin
                {
                    return Err(PhosError::new(
                        hl_file,
                        *dep_span,
                        format!(
                            "Methoden-Kollision auf Typ `{}`: Methode `{mname}` existiert bereits ({}) und kollidiert mit {}.",
                            canon_ty.1,
                            existing.origin.describe(),
                            mentry.origin.describe()
                        ),
                    )
                    .with_hint("Methoden dürfen in Phos nicht überschrieben oder aus zwei Modulen doppelt definiert werden."));
                }
                vis_for_ty.insert(mname.clone(), mentry.clone());
                trans_for_ty.insert(mname.clone(), mentry.clone());
            }
        }
    }

    // 4. Register all `def Recv.method(...)` defined in THIS module (inherent vs extension).
    let mut ext_trait_groups: Vec<(CanonicalTypeId, String, String, Vec<usize>)> = Vec::new();
    let mut ext_trait_pos: HashMap<CanonicalTypeId, usize> = HashMap::new();
    let mut ext_fn_indices: HashSet<usize> = HashSet::new();

    for (idx, item) in prog.items.iter().enumerate() {
        let Item::Fn(f) = item else { continue };
        let Some(recv_path) = &f.receiver else {
            continue;
        };

        let (canon_ty, target_rust_path) = resolve_receiver_type(
            recv_path, f.span, mod_name, &info, dep_infos, std_names, hl_file,
        )?;

        let vis_for_ty = visible_methods.entry(canon_ty.clone()).or_default();
        if let Some(existing) = vis_for_ty.get(&f.name) {
            return Err(PhosError::new(
                hl_file,
                f.span,
                format!(
                    "Methoden-Kollision auf Typ `{}`: Methode `{}` existiert bereits ({}) und darf nicht überschrieben werden.",
                    canon_ty.1,
                    f.name,
                    existing.origin.describe()
                ),
            )
            .with_hint("Wähle einen eindeutigen Methodennamen; Überschreiben oder Mergen von Methoden ist verboten."));
        }

        let params: Vec<(String, Option<TypeExpr>, Option<AttachKind>)> = f
            .params
            .iter()
            .filter(|p| !p.is_self)
            .map(|p| (p.name.clone(), p.ty.clone(), p.attach))
            .collect();
        let ret = f.ret.as_ref().map(|r| r.ty.clone());
        let has_self = f.has_self();
        let self_mode = f.params.first().map_or(SelfMode::None, Param::self_mode);

        if canon_ty.0 == mod_name {
            let entry = MethodEntry {
                origin: MethodOrigin::Inherent {
                    defining_mod: mod_name.to_string(),
                },
                has_self,
                self_mode,
                params,
                ret,
            };
            vis_for_ty.insert(f.name.clone(), entry.clone());
            info.inherent_methods
                .entry(canon_ty.1.clone())
                .or_default()
                .insert(f.name.clone(), entry);
        } else {
            let trait_name = format!(
                "__PhosExt_{}_{}",
                sanitize_ident(mod_name),
                sanitize_ident(&canon_ty.1)
            );
            let entry = MethodEntry {
                origin: MethodOrigin::Extension {
                    ext_mod: mod_name.to_string(),
                    trait_name: trait_name.clone(),
                },
                has_self,
                self_mode,
                params,
                ret,
            };
            vis_for_ty.insert(f.name.clone(), entry.clone());
            info.extension_methods
                .entry(canon_ty.clone())
                .or_default()
                .insert(f.name.clone(), entry.clone());
            merged_transitive_exts
                .entry(canon_ty.clone())
                .or_default()
                .insert(f.name.clone(), entry);
            info.has_own_extensions = true;
            ext_fn_indices.insert(idx);

            if let Some(&pos) = ext_trait_pos.get(&canon_ty) {
                ext_trait_groups[pos].3.push(idx);
            } else {
                let pos = ext_trait_groups.len();
                ext_trait_pos.insert(canon_ty.clone(), pos);
                ext_trait_groups.push((canon_ty, trait_name, target_rust_path, vec![idx]));
            }
        }
    }

    info.transitive_extensions = merged_transitive_exts;

    let ext_traits: Vec<ExtensionTraitSpec> = ext_trait_groups
        .into_iter()
        .map(
            |(_, trait_name, target_rust_path, fn_indices)| ExtensionTraitSpec {
                trait_name,
                target_rust_path,
                fn_indices,
            },
        )
        .collect();

    // Keep an independent, unique signature proof for ordinary local free
    // functions. The general lookup also serves constructors, methods and
    // imported symbols and does not establish a lexical call identity.
    let mut direct_shift_signatures = HashMap::new();
    for item in &prog.items {
        if let Item::Fn(f) = item
            && f.receiver.is_none()
        {
            let signature = (f.foreign.is_none() && f.generics.is_empty()).then(|| {
                f.params
                    .iter()
                    .map(|p| {
                        if p.is_self || p.attach.is_some() {
                            None
                        } else {
                            p.ty.as_ref().and_then(DirectShiftParameter::from_type)
                        }
                    })
                    .collect::<Vec<_>>()
            });
            direct_shift_signatures
                .entry(f.name.clone())
                .and_modify(|previous| *previous = None)
                .or_insert(signature);
        }
    }

    // 5. Flow-sensitive checking & prefix-free variant rewriting on all function/method bodies.
    let mut checker = BodyChecker {
        mod_name,
        hl_file,
        info: &info,
        dep_infos,
        visible_methods: &visible_methods,
        var_types: Vec::new(),
        declared_shift_widths: Vec::new(),
        direct_shift_signatures: &direct_shift_signatures,
        in_object_entries: false,
        in_with_entries: false,
        smart_casts: Vec::new(),
        current_ret: None,
    };

    checker.push_scope();
    for item in &mut prog.items {
        if let Item::Const(c) = item
            && let Some(kind) = c.ty.as_ref().and_then(WideNumberKind::from_type)
        {
            let constant = checker.untyped_number(&c.value);
            if !wide::literal(&mut c.value, kind, hl_file, constant)? {
                return Err(PhosError::new(
                    hl_file,
                    c.value.span(),
                    if kind == WideNumberKind::Rational {
                        "Rational-Konstanten benötigen ein Dezimalliteral oder einen Bruch aus zwei Ganzzahlliteralen."
                    } else {
                        "Breite Modulkonstanten benötigen ein Dezimalliteral."
                    },
                ));
            }
            // Numeric constant propagation must see the checked value, too.
            prog.constants.insert(c.name.clone(), c.value.clone());
        }
        if let Item::Const(c) = item {
            checker.bind_value(&c.name, c.ty.as_ref(), &c.value);
        }
    }
    for item in &mut prog.items {
        if let Item::Fn(f) = item {
            checker.check_fn(f)?;
        }
    }

    Ok(CheckedModuleOutput {
        program: prog,
        type_info: info,
        ext_traits,
        ext_fn_indices,
    })
}

fn sanitize_ident(s: &str) -> String {
    s.replace(['-', '/', ':'], "_")
}

pub fn lowercase_builtin_suggestion(name: &str) -> Option<&'static str> {
    match name {
        "isize" => Some("Isize"),
        "rational" => Some("Rational"),
        "bigint" => Some("BigInt"),
        "int" => Some("Int"),
        "float" => Some("Float"),
        "bool" => Some("Bool"),
        "str" => Some("Str"),
        "char" => Some("Char"),
        "i8" => Some("I8"),
        "i16" => Some("I16"),
        "i32" => Some("I32"),
        "i64" => Some("I64"),
        "i128" => Some("I128"),
        "i256" => Some("I256"),
        "i512" => Some("I512"),
        "i1024" => Some("I1024"),
        "i2048" => Some("I2048"),
        "i4096" => Some("I4096"),
        "u8" => Some("U8"),
        "u16" => Some("U16"),
        "u32" => Some("U32"),
        "u64" => Some("U64"),
        "u128" => Some("U128"),
        "u256" => Some("U256"),
        "u512" => Some("U512"),
        "u1024" => Some("U1024"),
        "u2048" => Some("U2048"),
        "u4096" => Some("U4096"),
        "usize" => Some("Usize"),
        "f32" => Some("F32"),
        "f64" => Some("F64"),
        "f128" => Some("F128"),
        "f256" => Some("F256"),
        "f512" => Some("F512"),
        "f1024" => Some("F1024"),
        "f2048" => Some("F2048"),
        "f4096" => Some("F4096"),
        "list" => Some("List"),
        "map" => Some("Map"),
        _ => None,
    }
}

pub fn is_builtin_copy_type_name(name: &str) -> bool {
    matches!(
        lowercase_builtin_suggestion(name).unwrap_or(name),
        "Isize"
            | "Int"
            | "Float"
            | "Bool"
            | "Char"
            | "I8"
            | "I16"
            | "I32"
            | "I64"
            | "I128"
            | "U8"
            | "U16"
            | "U32"
            | "U64"
            | "U128"
            | "Usize"
            | "F32"
            | "F64"
            | "None"
    )
}

pub fn is_builtin_float_type_name(name: &str) -> bool {
    matches!(
        lowercase_builtin_suggestion(name).unwrap_or(name),
        "Float" | "F32" | "F64" | "F128" | "F256" | "F512" | "F1024" | "F2048" | "F4096"
    )
}

pub fn is_type_copy(
    ty: &TypeExpr,
    local: &ModuleTypeInfo,
    deps: &HashMap<String, ModuleTypeInfo>,
) -> bool {
    match ty {
        TypeExpr::FnType { .. } => true,
        TypeExpr::Optional { inner, .. } => is_type_copy(inner, local, deps),
        TypeExpr::Named { path, args, .. } => {
            if !args.is_empty() {
                return false;
            }
            if path.len() == 1 {
                let n = &path[0];
                if is_builtin_copy_type_name(n) || local.copy_types.contains(n) {
                    return true;
                }
                if let Some((src_mod, src_sym)) = local.imported_symbols.get(n)
                    && let Some(canon) = resolve_canonical_in_deps(src_mod, src_sym, deps)
                    && let Some(di) = deps.get(&canon.0)
                {
                    return di.copy_types.contains(&canon.1);
                }
                false
            } else if path.len() == 2 {
                if let Some(canon) = resolve_canonical_in_deps(&path[0], &path[1], deps)
                    && let Some(di) = deps.get(&canon.0)
                {
                    return di.copy_types.contains(&canon.1);
                }
                false
            } else {
                false
            }
        }
    }
}

pub fn is_type_float(
    ty: &TypeExpr,
    local: &ModuleTypeInfo,
    deps: &HashMap<String, ModuleTypeInfo>,
) -> bool {
    match ty {
        TypeExpr::Named { path, args, .. } if args.is_empty() && path.len() == 1 => {
            if is_builtin_float_type_name(&path[0]) {
                return true;
            }
            if let Some(TypeKindInfo::Newtype { base, .. }) = local.defined_types.get(&path[0]) {
                return is_type_float(base, local, deps);
            }
            if let Some((sm, ss)) = local.imported_symbols.get(&path[0])
                && let Some(canon) = resolve_canonical_in_deps(sm, ss, deps)
                && let Some(di) = deps.get(&canon.0)
                && let Some(TypeKindInfo::Newtype { base, .. }) = di.defined_types.get(&canon.1)
            {
                return is_type_float(base, di, deps);
            }
            false
        }
        TypeExpr::Named { path, args, .. } if args.is_empty() && path.len() == 2 => {
            if let Some(canon) = resolve_canonical_in_deps(&path[0], &path[1], deps)
                && let Some(di) = deps.get(&canon.0)
                && let Some(TypeKindInfo::Newtype { base, .. }) = di.defined_types.get(&canon.1)
            {
                return is_type_float(base, di, deps);
            }
            false
        }
        _ => false,
    }
}

fn validate_all_type_exprs(program: &Program, hl_file: &str) -> Result<(), PhosError> {
    for item in &program.items {
        match item {
            Item::TypeAll(s) => {
                for f in &s.fields {
                    validate_type_expr(&f.ty, hl_file)?;
                    if let Some(e) = &f.default {
                        validate_expr_types(e, hl_file)?;
                    }
                }
            }
            Item::TypeOne(e) => {
                for from in &e.from_errors {
                    validate_type_expr(&from.ty, hl_file)?;
                }
                for v in &e.variants {
                    for f in &v.fields {
                        validate_type_expr(&f.ty, hl_file)?;
                        if let Some(e) = &f.default {
                            validate_expr_types(e, hl_file)?;
                        }
                    }
                }
            }
            Item::Alias(_, ty) => validate_type_expr(ty, hl_file)?,
            Item::Const(c) => {
                if let Some(t) = &c.ty {
                    validate_type_expr(t, hl_file)?;
                }
                validate_expr_types(&c.value, hl_file)?;
            }
            Item::Unit(_) | Item::TypeAny(_) => {}
            Item::TypeNewtype(n) => {
                validate_type_expr(&n.base, hl_file)?;
            }
            Item::Fn(f) => {
                for p in &f.params {
                    if let Some(t) = &p.ty {
                        validate_borrowed_slice_type(t, hl_file)?;
                        if t.is_slice()
                            && !matches!(p.attach, None | Some(AttachKind::Mut | AttachKind::Read))
                        {
                            return Err(PhosError::new(
                                hl_file,
                                t.span(),
                                "Slice-Parameter müssen geliehen werden.",
                            ));
                        }
                    }
                }
                if let Some(r) = &f.ret {
                    if matches!(r.attach, Some(AttachKind::Read | AttachKind::Mut)) {
                        validate_borrowed_slice_type(&r.ty, hl_file)?;
                    } else {
                        validate_type_expr(&r.ty, hl_file)?;
                    }
                }
                validate_stmts_types(&f.body, hl_file)?;
            }
        }
    }
    Ok(())
}

fn validate_stmts_types(stmts: &[Stmt], hl_file: &str) -> Result<(), PhosError> {
    for s in stmts {
        match s {
            Stmt::Bind { ty, value, .. } | Stmt::Assign { ty, value, .. } => {
                if let Some(t) = ty {
                    validate_borrowed_slice_type(t, hl_file)?;
                }
                validate_expr_types(value, hl_file)?;
            }
            Stmt::CompoundAssign { target, value, .. } => {
                validate_expr_types(target, hl_file)?;
                validate_expr_types(value, hl_file)?;
            }
            Stmt::Return { value: Some(v), .. } => validate_expr_types(v, hl_file)?,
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
                    validate_expr_types(c, hl_file)?;
                    validate_stmts_types(b, hl_file)?;
                }
                if let Some(eb) = else_body {
                    validate_stmts_types(eb, hl_file)?;
                }
            }
            Stmt::While { cond, body, .. } => {
                validate_expr_types(cond, hl_file)?;
                validate_stmts_types(body, hl_file)?;
            }
            Stmt::For { iter, body, .. } => {
                validate_expr_types(iter, hl_file)?;
                validate_stmts_types(body, hl_file)?;
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                if let Some(e) = scrutinee {
                    validate_expr_types(e, hl_file)?;
                }
                validate_arm_types(arms, hl_file)?;
            }
            Stmt::Start { tasks, .. }
            | Stmt::Wait { tasks, .. }
            | Stmt::With { body: tasks, .. } => validate_stmts_types(tasks, hl_file)?,
            Stmt::Drop { expr, .. } | Stmt::Expr { expr, .. } => {
                validate_expr_types(expr, hl_file)?;
            }
            Stmt::Break { .. }
            | Stmt::Continue { .. }
            | Stmt::Extern { .. }
            | Stmt::Return { value: None, .. } => {}
        }
    }
    Ok(())
}

fn validate_expr_types(expr: &Expr, hl_file: &str) -> Result<(), PhosError> {
    match expr {
        Expr::ForeignBlock { ret, inputs, .. } => {
            if let Some(t) = ret {
                validate_type_expr(t, hl_file)?;
            }
            for e in inputs {
                validate_expr_types(e, hl_file)?;
            }
        }
        Expr::Object { head, body, .. } => {
            validate_expr_types(head, hl_file)?;
            validate_stmts_types(body, hl_file)?;
        }
        Expr::Map(pairs, _) => {
            for (k, v) in pairs {
                validate_expr_types(k, hl_file)?;
                validate_expr_types(v, hl_file)?;
            }
        }
        Expr::Cast(e, _) | Expr::UnitRaw(e, _) | Expr::Convert(e, ..) | Expr::UnitWrap(_, e, _) => {
            validate_expr_types(e, hl_file)?
        }
        Expr::Format(items, _) | Expr::List(items, _) => {
            for i in items {
                validate_expr_types(i, hl_file)?;
            }
        }
        Expr::Field { object, .. }
        | Expr::Unary { expr: object, .. }
        | Expr::Try { expr: object, .. }
        | Expr::Attach { expr: object, .. } => validate_expr_types(object, hl_file)?,
        Expr::Call { callee, args, .. } => {
            validate_expr_types(callee, hl_file)?;
            for a in args {
                validate_expr_types(&a.value, hl_file)?;
            }
        }
        Expr::Index { object, index, .. } => {
            validate_expr_types(object, hl_file)?;
            validate_expr_types(index, hl_file)?;
        }
        Expr::Range { start, end, .. } => {
            validate_expr_types(start, hl_file)?;
            validate_expr_types(end, hl_file)?;
        }
        Expr::Binary { left, right, .. } => {
            validate_expr_types(left, hl_file)?;
            validate_expr_types(right, hl_file)?;
        }
        Expr::OrElse { expr, fallback, .. } => {
            validate_expr_types(expr, hl_file)?;
            validate_expr_types(fallback, hl_file)?;
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            if let Some(e) = scrutinee {
                validate_expr_types(e, hl_file)?;
            }
            validate_arm_types(arms, hl_file)?;
        }
        Expr::If {
            branches,
            else_body,
            ..
        } => {
            for (c, b) in branches {
                validate_expr_types(c, hl_file)?;
                validate_stmts_types(b, hl_file)?;
            }
            validate_stmts_types(else_body, hl_file)?;
        }
        Expr::OrMatch { expr, arms, .. } => {
            validate_expr_types(expr, hl_file)?;
            validate_arm_types(arms, hl_file)?;
        }
        _ => {}
    }
    Ok(())
}

fn validate_arm_types(arms: &[MatchArm], hl_file: &str) -> Result<(), PhosError> {
    for arm in arms {
        if let Pattern::Condition(cond) = &arm.pattern {
            validate_expr_types(cond, hl_file)?;
        }
        match &arm.body {
            MatchBody::Expr(e) => validate_expr_types(e, hl_file)?,
            MatchBody::Block(b) => validate_stmts_types(b, hl_file)?,
        }
    }
    Ok(())
}

fn validate_borrowed_slice_type(ty: &TypeExpr, hl_file: &str) -> Result<(), PhosError> {
    if ty.is_slice() {
        let TypeExpr::Named { args, span, .. } = ty else {
            unreachable!()
        };
        let [element] = args.as_slice() else {
            return Err(PhosError::new(
                hl_file,
                *span,
                "Slice benötigt genau einen Elementtyp.",
            ));
        };
        return validate_type_expr(element, hl_file);
    }
    validate_type_expr(ty, hl_file)
}

fn validate_type_expr(ty: &TypeExpr, hl_file: &str) -> Result<(), PhosError> {
    if ty.is_slice() {
        return Err(PhosError::new(
            hl_file,
            ty.span(),
            "Slice[T] ist nur als geliehener Parameter oder lokale Bindung verfügbar.",
        ));
    }
    match ty {
        TypeExpr::Optional { inner, .. } => validate_type_expr(inner, hl_file),
        TypeExpr::FnType { params, ret, .. } => {
            for p in params {
                validate_type_expr(p, hl_file)?;
            }
            if let Some(r) = ret {
                validate_type_expr(r, hl_file)?;
            }
            Ok(())
        }
        TypeExpr::Named { path, args, span } => {
            if let Some(last) = path.last() {
                let trimmed = last.strip_prefix('_').unwrap_or(last);
                if path.len() == 1
                    && let Some(suggested) = lowercase_builtin_suggestion(last)
                {
                    return Err(PhosError::new(
                        hl_file,
                        *span,
                        format!("Schreibe `{suggested}` statt `{last}`."),
                    ));
                }
                if !trimmed
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_uppercase())
                {
                    return Err(PhosError::new(
                        hl_file,
                        *span,
                        format!(
                            "Typname `{last}` muss mit einem Großbuchstaben beginnen (PascalCase)."
                        ),
                    )
                    .with_hint("Alle Typen beginnen in Phos groß (nach optionalem `_`)."));
                }
            }
            for a in args {
                validate_type_expr(a, hl_file)?;
            }
            Ok(())
        }
    }
}

fn eval_any_preset(
    expr: &Expr,
    known: &HashMap<String, u64>,
    type_name: &str,
    hl_file: &str,
) -> Result<u64, PhosError> {
    match expr {
        Expr::Ident(name, sp) => known.get(name).copied().ok_or_else(|| {
            PhosError::new(
                hl_file,
                *sp,
                format!("Unbekanntes Flag `{name}` in Preset von `{type_name}`."),
            )
            .with_hint(
                "Presets dürfen nur zuvor definierte Flags/Presets desselben `any`-Typs verwenden.",
            )
        }),
        Expr::Binary {
            op,
            left,
            right,
            span,
        } => {
            let l = eval_any_preset(left, known, type_name, hl_file)?;
            let r = eval_any_preset(right, known, type_name, hl_file)?;
            match op {
                BinaryOp::Add => Ok(l | r),
                BinaryOp::Sub => Ok(l & !r),
                _ => Err(PhosError::new(
                    hl_file,
                    *span,
                    format!(
                        "Ungültiger Operator in Preset von `{type_name}` (erlaubt sind `+` und `-`)."
                    ),
                )),
            }
        }
        other => Err(PhosError::new(
            hl_file,
            other.span(),
            format!("Ungültiger Ausdruck in Preset von `{type_name}`."),
        )
        .with_hint("Beispiel: `Editor := Read + Write`.")),
    }
}

fn resolve_canonical_in_deps(
    mod_name: &str,
    sym_name: &str,
    deps: &HashMap<String, ModuleTypeInfo>,
) -> Option<CanonicalTypeId> {
    let mut cur_mod = mod_name.to_string();
    let mut cur_sym = sym_name.to_string();
    let mut visited = HashSet::new();
    while visited.insert((cur_mod.clone(), cur_sym.clone())) {
        let info = deps.get(&cur_mod)?;
        if info.defined_types.contains_key(&cur_sym) {
            return Some((cur_mod, cur_sym));
        }
        if let Some((next_mod, next_sym)) = info.imported_symbols.get(&cur_sym) {
            cur_mod = next_mod.clone();
            cur_sym = next_sym.clone();
        } else {
            return None;
        }
    }
    None
}

fn resolve_receiver_type(
    recv_path: &[String],
    span: Span,
    mod_name: &str,
    local: &ModuleTypeInfo,
    deps: &HashMap<String, ModuleTypeInfo>,
    std_names: &HashSet<String>,
    hl_file: &str,
) -> Result<(CanonicalTypeId, String), PhosError> {
    if recv_path.len() == 1 {
        let name = &recv_path[0];
        if local.defined_types.contains_key(name) {
            return Ok(((mod_name.to_string(), name.clone()), name.clone()));
        }
        if let Some((src_mod, src_sym)) = local.imported_symbols.get(name) {
            if let Some(canon) = resolve_canonical_in_deps(src_mod, src_sym, deps) {
                return Ok((canon, name.clone()));
            }
            if std_names.contains(src_mod) {
                return Ok(((src_mod.clone(), src_sym.clone()), name.clone()));
            }
        }
        return Err(PhosError::new(
            hl_file,
            span,
            format!("Unbekannter Typ `{name}` für Methoden-Definition."),
        )
        .with_hint("Importiere fremde Typen per `from <modul> import Typ` oder schreibe `def <modul>:Typ.methode(self):`."));
    }

    if recv_path.len() == 2 {
        let m = &recv_path[0];
        let t = &recv_path[1];
        if let Some(canon) = resolve_canonical_in_deps(m, t, deps) {
            return Ok((canon, format!("{m}::{t}")));
        }
        if std_names.contains(m) {
            return Ok(((m.clone(), t.clone()), format!("{m}::{t}")));
        }
        return Err(PhosError::new(
            hl_file,
            span,
            format!("Unbekannter Typ `{m}:{t}` für Methoden-Definition."),
        )
        .with_hint("Prüfe den Modul-Import (`import <modul>`) und den Typnamen."));
    }

    Err(PhosError::new(
        hl_file,
        span,
        format!("Ungültiger Typ-Empfänger `{}`.", recv_path.join(":")),
    ))
}

// ============================================================================
// Flow-Sensitive Body Checker, Const Evaluator & Guard Fact Environment
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
enum ConstVal {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Flags(CanonicalTypeId, u64),
    List(Vec<ConstVal>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelOp {
    Lt,
    Le,
    Eq,
}

#[derive(Debug, Clone, PartialEq)]
enum Fact {
    IntGe(String, i64),
    IntLe(String, i64),
    IntEq(String, i64),
    IntRemEq(String, i64, i64),
    FloatGe(String, f64),
    FloatGt(String, f64),
    FloatLe(String, f64),
    FloatLt(String, f64),
    FloatEq(String, f64),
    /// Normalized `lhs <op> rhs` where `<op>` is `Lt`, `Le`, or `Eq`.
    VarRel(String, RelOp, String),
    HasFlags(String, CanonicalTypeId, u64),
    PredTrue(String, Vec<String>),
}

#[derive(Debug, Clone, Default)]
struct FactEnv {
    const_vals: HashMap<String, ConstVal>,
    facts: Vec<Fact>,
}

impl FactEnv {
    fn invalidate(&mut self, var: &str) {
        self.const_vals.remove(var);
        self.facts.retain(|f| !fact_mentions(f, var));
    }

    fn set_const(&mut self, var: &str, val: ConstVal) {
        self.invalidate(var);
        if let ConstVal::Flags(ref cid, bits) = val {
            self.facts
                .push(Fact::HasFlags(var.to_string(), cid.clone(), bits));
        }
        self.const_vals.insert(var.to_string(), val);
    }

    fn add_flag_bits(&mut self, var: &str, cid: &CanonicalTypeId, bits: u64) {
        if let Some(ConstVal::Flags(_, cur)) = self.const_vals.get_mut(var) {
            *cur |= bits;
        }
        let mut updated = false;
        for f in &mut self.facts {
            if let Fact::HasFlags(v, c, b) = f
                && v == var
                && c == cid
            {
                *b |= bits;
                updated = true;
            }
        }
        if !updated {
            self.facts
                .push(Fact::HasFlags(var.to_string(), cid.clone(), bits));
        }
    }

    fn remove_flag_bits(&mut self, var: &str, cid: &CanonicalTypeId, bits: u64) {
        if let Some(ConstVal::Flags(_, cur)) = self.const_vals.get_mut(var) {
            *cur &= !bits;
        }
        for f in &mut self.facts {
            if let Fact::HasFlags(v, c, b) = f
                && v == var
                && c == cid
            {
                *b &= !bits;
            }
        }
    }

    fn int_min(&self, var: &str) -> Option<i64> {
        let mut best: Option<i64> = None;
        if let Some(ConstVal::Int(v)) = self.const_vals.get(var) {
            best = Some(*v);
        }
        for f in &self.facts {
            match f {
                Fact::IntGe(v, lo) | Fact::IntEq(v, lo) if v == var => {
                    best = Some(best.map_or(*lo, |b| b.max(*lo)));
                }
                _ => {}
            }
        }
        best
    }

    fn int_max(&self, var: &str) -> Option<i64> {
        let mut best: Option<i64> = None;
        if let Some(ConstVal::Int(v)) = self.const_vals.get(var) {
            best = Some(*v);
        }
        for f in &self.facts {
            match f {
                Fact::IntLe(v, hi) | Fact::IntEq(v, hi) if v == var => {
                    best = Some(best.map_or(*hi, |b| b.min(*hi)));
                }
                _ => {}
            }
        }
        best
    }

    fn proves_float_ge(&self, var: &str, bound: f64, strict: bool) -> bool {
        if let Some(ConstVal::Float(v)) = self.const_vals.get(var) {
            return if strict { *v > bound } else { *v >= bound };
        }
        for f in &self.facts {
            match f {
                Fact::FloatGe(v, lo) | Fact::FloatEq(v, lo) if v == var => {
                    if strict {
                        if *lo > bound {
                            return true;
                        }
                    } else if *lo >= bound {
                        return true;
                    }
                }
                Fact::FloatGt(v, lo) if v == var && *lo >= bound => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn proves_float_le(&self, var: &str, bound: f64, strict: bool) -> bool {
        if let Some(ConstVal::Float(v)) = self.const_vals.get(var) {
            return if strict { *v < bound } else { *v <= bound };
        }
        for f in &self.facts {
            match f {
                Fact::FloatLe(v, hi) | Fact::FloatEq(v, hi) if v == var => {
                    if strict {
                        if *hi < bound {
                            return true;
                        }
                    } else if *hi <= bound {
                        return true;
                    }
                }
                Fact::FloatLt(v, hi) if v == var && *hi <= bound => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }
}

fn fact_mentions(f: &Fact, var: &str) -> bool {
    match f {
        Fact::IntGe(v, _)
        | Fact::IntLe(v, _)
        | Fact::IntEq(v, _)
        | Fact::IntRemEq(v, _, _)
        | Fact::FloatGe(v, _)
        | Fact::FloatGt(v, _)
        | Fact::FloatLe(v, _)
        | Fact::FloatLt(v, _)
        | Fact::FloatEq(v, _)
        | Fact::HasFlags(v, _, _) => v == var,
        Fact::VarRel(a, _, b) => a == var || b == var,
        Fact::PredTrue(_, args) => args.iter().any(|a| a == var),
    }
}

#[derive(Debug, Clone)]
enum IfBranchType {
    Diverges,
    NoneLit(Span),
    Void(Span),
    Concrete(TypeExpr, bool),
    Unknown,
}

fn explicit_native_collection(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { path, args, .. }
        if matches!(path.as_slice(), [name]
            if (matches!(name.as_str(), "List" | "list") && args.len() == 1)
            || (matches!(name.as_str(), "Map" | "map") && args.len() == 2)))
}

enum DirectShiftParameter {
    Scalar(u32),
    Collection(TypeExpr),
}

impl DirectShiftParameter {
    fn from_type(ty: &TypeExpr) -> Option<Self> {
        if let Some(width) = crate::data_types_check::declared_integer_width(ty) {
            Some(Self::Scalar(width))
        } else if explicit_native_collection(ty) {
            Some(Self::Collection(ty.clone()))
        } else {
            None
        }
    }
}

#[derive(Default)]
struct DeclaredShiftBinding {
    scalar_width: Option<u32>,
    // Only explicit mutable locals already initialized by owned matching
    // collection literals obtain this proof. Never inferred or a parameter.
    owned_collection: Option<TypeExpr>,
}

struct LocalBinding {
    ty: TypeExpr,
    untyped_number: Option<UntypedNumber>,
    known_zero: bool,
    fractional: Option<WideLiteral>,
}

struct BodyChecker<'a> {
    mod_name: &'a str,
    hl_file: &'a str,
    info: &'a ModuleTypeInfo,
    dep_infos: &'a HashMap<String, ModuleTypeInfo>,
    visible_methods: &'a HashMap<CanonicalTypeId, HashMap<String, MethodEntry>>,
    var_types: Vec<HashMap<String, LocalBinding>>,
    // Inferred literals can receive a different Rust type from context.
    // Track explicit integer declarations separately, including unknown
    // shadowing bindings that must hide outer widths.
    declared_shift_widths: Vec<HashMap<String, DeclaredShiftBinding>>,
    direct_shift_signatures: &'a HashMap<String, Option<Vec<Option<DirectShiftParameter>>>>,
    // Object-field assignment targets are not lexical identifiers.
    in_object_entries: bool,
    in_with_entries: bool,
    smart_casts: Vec<HashMap<crate::errors_opt::SmartCastTarget, TypeExpr>>,
    current_ret: Option<TypeExpr>,
}

impl<'a> BodyChecker<'a> {
    fn push_scope(&mut self) {
        self.var_types.push(HashMap::new());
        self.declared_shift_widths.push(HashMap::new());
        self.smart_casts.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.var_types.pop();
        self.declared_shift_widths.pop();
        self.smart_casts.pop();
    }

    fn add_smart_cast(&mut self, target: crate::errors_opt::SmartCastTarget, inner_ty: TypeExpr) {
        if let Some(frame) = self.smart_casts.last_mut() {
            frame.insert(target, inner_ty);
        }
    }

    fn lookup_smart_cast(&self, target: &crate::errors_opt::SmartCastTarget) -> Option<TypeExpr> {
        self.smart_casts
            .iter()
            .rev()
            .find_map(|f| f.get(target).cloned())
    }

    fn lookup_target_raw_type(
        &self,
        target: &crate::errors_opt::SmartCastTarget,
    ) -> Option<TypeExpr> {
        let mut cur = self.lookup_var_type(&target.root)?;
        for field in &target.fields {
            let canonical = self.resolve_type_canonical(&cur)?;
            cur = match self.get_type_kind(&canonical)? {
                TypeKindInfo::All { fields, .. } => {
                    fields.iter().find(|(name, _)| name == field)?.1.clone()
                }
                TypeKindInfo::Newtype { base, .. } if field == "value" => base.clone(),
                _ => return None,
            };
        }
        Some(cur)
    }

    fn apply_optional_targets(&mut self, targets: &[crate::errors_opt::SmartCastTarget]) {
        for t in targets {
            if let Some(raw_ty) = self.lookup_target_raw_type(t)
                && let Some(inner) = crate::errors_opt::is_optional_type(&raw_ty)
            {
                self.add_smart_cast(t.clone(), inner.clone());
            }
        }
    }

    fn bind_var(&mut self, name: &str, ty: Option<TypeExpr>) {
        if let Some(scope) = self.declared_shift_widths.last_mut() {
            scope.insert(name.to_string(), DeclaredShiftBinding::default());
        }
        if let Some(t) = ty
            && let Some(scope) = self.var_types.last_mut()
        {
            scope.insert(
                name.to_string(),
                LocalBinding {
                    ty: t,
                    untyped_number: None,
                    known_zero: false,
                    fractional: None,
                },
            );
        }
    }

    fn bind_value(&mut self, name: &str, ty: Option<&TypeExpr>, value: &Expr) {
        let fixed = crate::checker::is_const_name(name);
        let fractional = if fixed {
            self.fractional_value(value)
        } else {
            None
        };
        self.bind_var(name, ty.cloned().or_else(|| self.infer_expr_type(value)));
        if fixed && let Some(binding) = self.var_types.last_mut().and_then(|s| s.get_mut(name)) {
            if ty.is_none() {
                binding.untyped_number = value.number_literal();
            }
            binding.known_zero = crate::data_types_check::zero(value);
            binding.fractional = fractional;
        }
    }

    fn record_declared_shift_width(&mut self, name: &str, ty: Option<&TypeExpr>) {
        if let Some(scope) = self.declared_shift_widths.last_mut()
            && let Some(binding) = scope.get_mut(name)
        {
            binding.scalar_width = ty.and_then(crate::data_types_check::declared_integer_width);
        }
    }

    fn record_owned_collection_binding(&mut self, name: &str, ty: Option<&TypeExpr>, value: &Expr) {
        if self.in_object_entries || self.in_with_entries || !crate::checker::is_lower_name(name) {
            return;
        }
        let Some(ty @ TypeExpr::Named { path, .. }) = ty else {
            return;
        };
        if !explicit_native_collection(ty)
            || !matches!((value,path.as_slice()),
                (Expr::List(..), [name]) if matches!(name.as_str(), "List" | "list"))
                && !matches!((value,path.as_slice()),
                (Expr::Map(..), [name]) if matches!(name.as_str(), "Map" | "map"))
        {
            return;
        }
        if let Some(scope) = self.declared_shift_widths.last_mut()
            && let Some(binding) = scope.get_mut(name)
        {
            binding.owned_collection = Some(ty.clone());
        }
    }

    fn known_owned_collection(&self, name: &str) -> Option<&TypeExpr> {
        self.declared_shift_widths
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .and_then(|binding| binding.owned_collection.as_ref())
    }

    fn known_shift_width(&self, expr: &Expr) -> Option<u32> {
        match expr {
            Expr::Ident(name, _) => self
                .declared_shift_widths
                .iter()
                .rev()
                .find_map(|scope| scope.get(name))
                .and_then(|binding| binding.scalar_width),
            Expr::Binary {
                op: BinaryOp::Shl | BinaryOp::Shr,
                left,
                ..
            }
            | Expr::Unary {
                op: UnaryOp::Neg,
                expr: left,
                ..
            } => self.known_shift_width(left),
            Expr::Binary {
                op, left, right, ..
            } if crate::data_types_check::preserves_integer_type(*op) => {
                let w = self.known_shift_width(left)?;
                (self.known_shift_width(right) == Some(w)).then_some(w)
            }
            _ => None,
        }
    }

    fn check_shift_distance(
        &self,
        left: &Expr,
        distance: &Expr,
        context: Option<u32>,
    ) -> Result<(), PhosError> {
        let width = self.known_shift_width(left).or_else(|| {
            // Only a native scalar literal tree can take this width from
            // an explicit scalar result context. Opaque/callable/foreign
            // expressions retain the conversion bound and runtime guard.
            crate::data_types_check::integer_literal_tree(left).then_some(context.unwrap_or(128))
        });
        if crate::data_types_check::invalid_literal_shift(distance, width) {
            return Err(PhosError::new(
                self.hl_file,
                distance.span(),
                "Ungültiger Shift-Abstand in konstantem Ausdruck.",
            ));
        }
        Ok(())
    }

    fn check_shift_context(&self, value: &Expr, width: u32) -> Result<(), PhosError> {
        match value {
            Expr::Binary {
                op: BinaryOp::Shl | BinaryOp::Shr,
                left,
                right,
                ..
            } => {
                self.check_shift_distance(left, right, Some(width))?;
                // The distance has its own independent integer type.
                self.check_shift_context(left, width)
            }
            Expr::Binary {
                op, left, right, ..
            } if crate::data_types_check::preserves_integer_type(*op)
                && crate::data_types_check::integer_literal_tree(value) =>
            {
                self.check_shift_context(left, width)?;
                self.check_shift_context(right, width)
            }
            Expr::Unary {
                op: UnaryOp::Neg,
                expr,
                ..
            } => self.check_shift_context(expr, width),
            _ => Ok(()),
        }
    }

    // Only the explicit type and matching literal shape establish a leaf
    // width. Never infer a width from an opaque element, sibling, or alias.
    fn check_explicit_collection_literal_shift_context(
        &self,
        value: &Expr,
        expected_ty: &TypeExpr,
    ) -> Result<(), PhosError> {
        if let Some(width) = crate::data_types_check::declared_integer_width(expected_ty) {
            if crate::data_types_check::integer_literal_tree(value) {
                self.check_shift_context(value, width)?;
            }
            return Ok(());
        }
        let TypeExpr::Named { path, args, .. } = expected_ty else {
            return Ok(());
        };
        match (value, path.as_slice(), args.as_slice()) {
            (Expr::List(items, _), [name], [element])
                if matches!(name.as_str(), "List" | "list") =>
            {
                for item in items {
                    self.check_explicit_collection_literal_shift_context(item, element)?;
                }
            }
            (Expr::Map(pairs, _), [name], [key, element])
                if matches!(name.as_str(), "Map" | "map") =>
            {
                for (k, v) in pairs {
                    self.check_explicit_collection_literal_shift_context(k, key)?;
                    self.check_explicit_collection_literal_shift_context(v, element)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn check_direct_shift_arguments(
        &self,
        callee: &Expr,
        args: &[CallArg],
    ) -> Result<(), PhosError> {
        let Expr::Ident(name, _) = callee else {
            return Ok(());
        };
        if self.in_object_entries
            || self.in_with_entries
            || !crate::checker::is_lower_name(name)
            || name == "print"
            || (name == "len" && args.len() == 1)
            || self.info.imported_symbols.contains_key(name)
            || self.resolve_constructor_type(callee).is_some()
            || self
                .declared_shift_widths
                .iter()
                .any(|scope| scope.contains_key(name))
        {
            return Ok(());
        }
        let Some(Some(parameters)) = self.direct_shift_signatures.get(name) else {
            return Ok(());
        };
        // Ordinary free-function lowering supports only positional arguments;
        // named constructor fields, unknown arity and callbacks are excluded.
        if parameters.len() != args.len() || args.iter().any(|arg| arg.name.is_some()) {
            return Ok(());
        }
        for (arg, parameter) in args.iter().zip(parameters) {
            match parameter {
                Some(DirectShiftParameter::Scalar(width))
                    if crate::data_types_check::integer_literal_tree(&arg.value) =>
                {
                    self.check_shift_context(&arg.value, *width)?;
                }
                Some(DirectShiftParameter::Collection(ty)) => {
                    self.check_explicit_collection_literal_shift_context(&arg.value, ty)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn lookup_var_type(&self, name: &str) -> Option<TypeExpr> {
        self.var_types
            .iter()
            .rev()
            .find_map(|s| s.get(name).map(|binding| binding.ty.clone()))
    }

    // An explicit receiver may shadow a type alias. An inferred variant's
    // qualifier comes from the expected type, never from a value binding.
    fn static_receiver_type(&self, object: &Expr, inferred_variant: bool) -> Option<TypeExpr> {
        let path = match object {
            Expr::Ident(name, _)
                if inferred_variant
                    || !self.var_types.iter().any(|scope| scope.contains_key(name)) =>
            {
                vec![name.clone()]
            }
            Expr::ModuleAccess { module, member, .. } => vec![module.clone(), member.clone()],
            _ => return None,
        };
        Some(TypeExpr::Named {
            path,
            args: vec![],
            span: object.span(),
        })
    }

    fn resolve_type_canonical(&self, ty: &TypeExpr) -> Option<CanonicalTypeId> {
        let TypeExpr::Named { path, .. } = ty else {
            return None;
        };
        if path.len() == 1 {
            let n = &path[0];
            if self.info.defined_types.contains_key(n) {
                return Some((self.mod_name.to_string(), n.clone()));
            }
            if let Some((src_mod, src_sym)) = self.info.imported_symbols.get(n) {
                return resolve_canonical_in_deps(src_mod, src_sym, self.dep_infos);
            }
            None
        } else if path.len() == 2 {
            resolve_canonical_in_deps(&path[0], &path[1], self.dep_infos)
        } else {
            None
        }
    }

    fn get_type_kind(&self, cid: &CanonicalTypeId) -> Option<&'a TypeKindInfo> {
        if cid.0 == self.mod_name {
            self.info.defined_types.get(&cid.1)
        } else {
            self.dep_infos
                .get(&cid.0)
                .and_then(|d| d.defined_types.get(&cid.1))
        }
    }

    fn check_writable_projection(&self, expr: &Expr) -> Result<(), PhosError> {
        match expr {
            Expr::Field {
                object,
                field,
                span,
                ..
            } => {
                if field == "value"
                    && let Some(cid) = self
                        .infer_expr_type(object)
                        .and_then(|ty| self.resolve_type_canonical(&ty))
                    && matches!(
                        self.get_type_kind(&cid),
                        Some(TypeKindInfo::Newtype {
                            where_clause: Some(_),
                            ..
                        })
                    )
                {
                    return Err(PhosError::new(
                        self.hl_file,
                        *span,
                        format!(
                            "`.value` von Newtype `{}` mit `where` ist schreibgeschützt.",
                            cid.1
                        ),
                    ));
                }
                self.check_writable_projection(object)
            }
            Expr::Index { object, .. }
            | Expr::Try { expr: object, .. }
            | Expr::Attach { expr: object, .. } => self.check_writable_projection(object),
            _ => Ok(()),
        }
    }

    fn check_fn(&mut self, f: &mut FnDecl) -> Result<(), PhosError> {
        self.push_scope();
        let mut facts = FactEnv::default();

        if let Some(recv_path) = &f.receiver {
            let recv_ty = TypeExpr::Named {
                path: recv_path.clone(),
                args: Vec::new(),
                span: f.span,
            };
            self.bind_var("self", Some(recv_ty));
        }

        for p in &f.params {
            if !p.is_self {
                self.bind_var(&p.name, p.ty.clone());
                self.record_declared_shift_width(&p.name, p.ty.as_ref());
            }
        }

        let prev_ret = self.current_ret.clone();
        self.current_ret = f.ret.as_ref().map(|r| r.ty.clone());

        // Only a direct statement in an ordinary owned free-function body
        // inherits an explicit collection return context. Do not pass this
        // through nested value blocks, tasks, borrowed or generic signatures.
        let collection_return = f
            .ret
            .as_ref()
            .filter(|ret| {
                f.receiver.is_none()
                    && f.foreign.is_none()
                    && f.generics.is_empty()
                    && ret.attach.is_none()
                    && explicit_native_collection(&ret.ty)
            })
            .map(|ret| &ret.ty);
        for stmt in &mut f.body {
            self.check_stmt_with_collection_return(stmt, &mut facts, collection_return)?;
        }

        self.current_ret = prev_ret;
        self.pop_scope();
        Ok(())
    }

    fn check_stmts(&mut self, stmts: &mut [Stmt], facts: &mut FactEnv) -> Result<(), PhosError> {
        for stmt in stmts {
            self.check_stmt(stmt, facts)?;
        }
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &mut Stmt, facts: &mut FactEnv) -> Result<(), PhosError> {
        self.check_stmt_with_collection_return(stmt, facts, None)
    }

    fn check_stmt_with_collection_return(
        &mut self,
        stmt: &mut Stmt,
        facts: &mut FactEnv,
        collection_return: Option<&TypeExpr>,
    ) -> Result<(), PhosError> {
        match stmt {
            Stmt::With { name, body, .. } => {
                facts.invalidate(name);
                let mut inner = facts.clone();
                self.push_scope();
                let previous = self.in_with_entries;
                self.in_with_entries = true;
                for stmt in body {
                    self.check_stmt(stmt, &mut inner)?;
                }
                self.in_with_entries = previous;
                self.pop_scope();
                Ok(())
            }
            Stmt::Extern { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => Ok(()),
            Stmt::Bind {
                name, ty, value, ..
            } => {
                if let Some(expected_ty) = ty.as_ref() {
                    self.rewrite_prefix_free_variant(value, expected_ty);
                    if let Some(width) =
                        crate::data_types_check::declared_integer_width(expected_ty)
                    {
                        self.check_shift_context(value, width)?;
                    } else if !self.in_object_entries && !self.in_with_entries {
                        // An implicit Some from a literal-only expression has the
                        // declared native payload width. The optional itself is
                        // not a scalar, and explicit constructors remain separate.
                        if crate::checker::is_lower_name(name)
                            && let TypeExpr::Optional { inner, .. } = expected_ty
                            && let Some(width) =
                                crate::data_types_check::declared_integer_width(inner)
                            && crate::data_types_check::integer_literal_tree(value)
                        {
                            self.check_shift_context(value, width)?;
                        }
                        self.check_explicit_collection_literal_shift_context(value, expected_ty)?;
                    }
                }
                self.check_expected(value, ty.as_ref(), facts)?;
                self.bind_value(name, ty.as_ref(), value);
                self.record_declared_shift_width(name, ty.as_ref());
                self.record_owned_collection_binding(name, ty.as_ref(), value);
                if let Some(cv) = self.eval_const(value, facts) {
                    facts.set_const(name, cv);
                } else {
                    facts.invalidate(name);
                }
                Ok(())
            }
            Stmt::Assign {
                target, ty, value, ..
            } => {
                self.check_writable_projection(target)?;
                let target_ty = ty.clone().or_else(|| self.infer_expr_type(target));
                if let Some(expected_ty) = target_ty.as_ref() {
                    self.rewrite_prefix_free_variant(value, expected_ty);
                }
                if !self.in_object_entries
                    && !self.in_with_entries
                    && matches!(target, Expr::Ident(..))
                    && let Some(width) = self.known_shift_width(target)
                {
                    self.check_shift_context(value, width)?;
                }
                if !self.in_object_entries
                    && !self.in_with_entries
                    && ty.is_none()
                    && let Expr::Ident(name, _) = target
                    && crate::checker::is_lower_name(name)
                    && let Some(expected) = self.known_owned_collection(name)
                {
                    self.check_explicit_collection_literal_shift_context(value, expected)?;
                }
                self.check_expected(value, target_ty.as_ref(), facts)?;
                if let Expr::Ident(name, _) = target {
                    let inferred = ty.clone().or_else(|| self.infer_expr_type(value));
                    if self.lookup_var_type(name).is_none() {
                        self.bind_var(name, inferred);
                    }
                    if let Some(cv) = self.eval_const(value, facts) {
                        facts.set_const(name, cv);
                    } else {
                        facts.invalidate(name);
                    }
                } else {
                    self.check_expr(target, facts)?;
                    if let Some(root) = root_ident(target) {
                        facts.invalidate(&root);
                    }
                }
                Ok(())
            }
            Stmt::CompoundAssign {
                target, op, value, ..
            } => {
                self.check_writable_projection(target)?;
                let ty = self.infer_expr_type(target);
                if *op == CompoundOp::Div
                    && ty
                        .as_ref()
                        .and_then(WideNumberKind::from_type)
                        .is_some_and(|kind| !kind.fractional())
                {
                    return Err(PhosError::new(
                        self.hl_file,
                        target.span(),
                        "Breite Ganzzahlen verwenden // für Ganzzahldivision.",
                    ));
                }
                self.check_expected(value, ty.as_ref(), facts)?;
                if *op == CompoundOp::Div {
                    self.check_zero_divisor(value)?;
                }
                self.check_expr(target, facts)?;
                if let Expr::Ident(name, _) = target {
                    if let Some(ConstVal::Flags(cid, bits)) = self.eval_const(value, facts) {
                        match op {
                            CompoundOp::Add => facts.add_flag_bits(name, &cid, bits),
                            CompoundOp::Sub => facts.remove_flag_bits(name, &cid, bits),
                            _ => facts.invalidate(name),
                        }
                    } else {
                        facts.invalidate(name);
                    }
                } else if let Some(root) = root_ident(target) {
                    facts.invalidate(&root);
                }
                Ok(())
            }
            Stmt::Return { value, wrapped, .. } => {
                if let Some(v) = value {
                    if let Some(ret_ty) = self.current_ret.clone() {
                        if let Some(width) =
                            crate::data_types_check::declared_integer_width(&ret_ty)
                        {
                            self.check_shift_context(v, width)?;
                        }
                        if let Some(collection) = collection_return {
                            self.check_explicit_collection_literal_shift_context(v, collection)?;
                        }
                        // A legacy return may construct a success variant named Ok or Err.
                        // Synthetic wrappers on split exits always belong to Result itself.
                        if !*wrapped
                            && let Some((ok, _)) = crate::errors_opt::is_result_type(&ret_ty)
                        {
                            self.rewrite_prefix_free_variant(v, ok);
                        }
                        let (payload, expected) = return_payload(v, &ret_ty, self.hl_file)?;
                        self.rewrite_prefix_free_variant(payload, expected);
                        self.check_expected(payload, Some(expected), facts)?;
                    } else {
                        self.check_expr(v, facts)?;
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
                let mut mutated = HashSet::new();
                for (cond, body) in branches.iter() {
                    collect_mutated_roots_expr(
                        cond,
                        &|obj, field| self.method_may_mutate(obj, field),
                        &mut mutated,
                    );
                    mutated.extend(collect_mutated_roots(body, &|obj, field| {
                        self.method_may_mutate(obj, field)
                    }));
                }
                if let Some(eb) = else_body {
                    mutated.extend(collect_mutated_roots(eb, &|obj, field| {
                        self.method_may_mutate(obj, field)
                    }));
                }

                let mut fallthrough_facts = facts.clone();
                let mut all_branches_checked = false;
                let mut negated_none_targets = Vec::new();

                for (cond, body) in branches.iter_mut() {
                    self.push_scope();
                    self.apply_optional_targets(&negated_none_targets);
                    self.check_expr(cond, &mut fallthrough_facts)?;
                    let mut branch_facts = fallthrough_facts.clone();
                    self.extract_facts(cond, &mut branch_facts);
                    let not_none = crate::errors_opt::extract_not_none_targets(cond);
                    self.apply_optional_targets(&not_none);
                    self.check_stmts(body, &mut branch_facts)?;
                    self.pop_scope();

                    negated_none_targets.extend(crate::errors_opt::extract_is_none_targets(cond));
                    // Negated condition holds for subsequent `elseif` / `else` and after early-return `if`!
                    if let Some(neg) = negate_expr(cond) {
                        self.extract_facts(&neg, &mut fallthrough_facts);
                    }
                }

                if let Some(eb) = else_body {
                    let mut else_facts = fallthrough_facts.clone();
                    self.push_scope();
                    self.apply_optional_targets(&negated_none_targets);
                    self.check_stmts(eb, &mut else_facts)?;
                    self.pop_scope();
                } else if branches.len() == 1 && always_terminates(&branches[0].1) {
                    // Single early-return guard: negated condition holds after `if`!
                    *facts = fallthrough_facts;
                    all_branches_checked = true;
                }

                if !all_branches_checked {
                    for v in mutated {
                        facts.invalidate(&v);
                    }
                }
                Ok(())
            }
            Stmt::While { cond, body, .. } => {
                let mut mutated = HashSet::new();
                mutated.extend(collect_mutated_roots(body, &|obj, field| {
                    self.method_may_mutate(obj, field)
                }));
                for v in &mutated {
                    facts.invalidate(v);
                }
                self.check_expr(cond, facts)?;
                let mut loop_facts = facts.clone();
                self.extract_facts(cond, &mut loop_facts);
                self.push_scope();
                self.check_stmts(body, &mut loop_facts)?;
                self.pop_scope();
                for v in &mutated {
                    facts.invalidate(v);
                }
                Ok(())
            }
            Stmt::For {
                var,
                iter,
                body,
                span,
                second,
                ..
            } => {
                self.check_expr(iter, facts)?;
                // Spec 05-types.md: Iteration is ONLY allowed over discrete ranges, NOT Float ranges!
                if let Expr::Range { start, end, .. } = iter {
                    let start_is_float = self.is_float_expr(start);
                    let end_is_float = self.is_float_expr(end);
                    if start_is_float || end_is_float {
                        return Err(PhosError::new(
                            self.hl_file,
                            *span,
                            "Iteration mit `for` ist über stetige `Float`-Ranges nicht erlaubt.",
                        )
                        .with_hint("Nutze diskrete Ganzzahl-Ranges wie `0..10` oder `0..=10`."));
                    }
                }
                let mut mutated = HashSet::new();
                mutated.extend(collect_mutated_roots(body, &|obj, field| {
                    self.method_may_mutate(obj, field)
                }));
                for v in &mutated {
                    facts.invalidate(v);
                }
                let (first_ty, second_ty) =
                    iter.iteration_types(self.infer_expr_type(iter), second.is_some());
                self.push_scope();
                self.bind_var(var, first_ty);
                if let Some(second) = second {
                    self.bind_var(second, second_ty);
                }
                let mut loop_facts = facts.clone();
                self.check_stmts(body, &mut loop_facts)?;
                self.pop_scope();
                for v in &mutated {
                    facts.invalidate(v);
                }
                Ok(())
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let sc_ty = if let Some(e) = scrutinee.as_mut() {
                    self.check_expr(e, facts)?;
                    self.infer_expr_type(e)
                } else {
                    None
                };
                let mut mutated = HashSet::new();
                for arm in arms {
                    if let Pattern::Condition(cond) = &mut arm.pattern {
                        self.check_expr(cond, facts)?;
                    }
                    self.qualify_pattern(&mut arm.pattern, sc_ty.as_ref());
                    let mut arm_facts = facts.clone();
                    self.push_scope();
                    self.bind_pattern_vars(&arm.pattern, sc_ty.as_ref(), true);
                    self.check_match_body(&mut arm.body, &mut arm_facts, &mut mutated, None)?;
                    self.pop_scope();
                }
                for v in mutated {
                    facts.invalidate(&v);
                }
                Ok(())
            }
            Stmt::Start { tasks, .. } | Stmt::Wait { tasks, .. } => self.check_stmts(tasks, facts),
            Stmt::Drop { expr, .. } | Stmt::Expr { expr, .. } => self.check_expr(expr, facts),
        }
    }

    fn check_expr(&mut self, expr: &mut Expr, facts: &mut FactEnv) -> Result<(), PhosError> {
        self.check_expected(expr, None, facts)
    }

    fn check_expected(
        &mut self,
        expr: &mut Expr,
        expected: Option<&TypeExpr>,
        facts: &mut FactEnv,
    ) -> Result<(), PhosError> {
        // The backend wraps a plain value in Some. Give its literals the
        // payload context here, without treating optional operands as numbers.
        let expected = if let Some(inner) = expected.and_then(crate::errors_opt::is_optional_type)
            && WideNumberKind::from_type(inner).is_some()
            && !crate::errors_opt::is_none_literal(expr)
        {
            if crate::errors_opt::is_explicit_some(expr)
                && let Expr::Call { args, .. } = expr
                && let [arg] = args.as_mut_slice()
            {
                return self.check_expected(&mut arg.value, Some(inner), facts);
            }
            Some(inner)
        } else {
            expected
        };
        if let Some(kind) = expected.and_then(WideNumberKind::from_type) {
            if wide::literal(expr, kind, self.hl_file, self.untyped_number(expr))? {
                return Ok(());
            }
            if !matches!(
                expr,
                Expr::Binary { .. } | Expr::Unary { .. } | Expr::If { .. } | Expr::Match { .. }
            ) && let Some(TypeExpr::Named { path, .. }) = self.infer_expr_type(expr)
                && let [name] = path.as_slice()
                && name != kind.name()
                && (WideNumberKind::from_name(name).is_some()
                    || crate::data_types_check::number(name).is_some()
                    || matches!(name.as_str(), "Bool" | "Str"))
            {
                return Err(PhosError::new(
                    self.hl_file,
                    expr.span(),
                    format!("Erwartet: {}, erhalten: {name}.", kind.name()),
                ));
            }
        }
        match expr {
            Expr::WideNumber(WideLiteral::Decimal(span_digits), span) => Err(PhosError::new(
                self.hl_file,
                *span,
                format!(
                    "Ganzzahl mit {} Stellen benötigt einen Typ I256/U256 bis I4096/U4096, BigInt oder Rational.",
                    span_digits.len()
                ),
            )),
            Expr::Int(_, _)
            | Expr::WideNumber(WideLiteral::Checked { .. } | WideLiteral::Fraction { .. }, _)
            | Expr::Float(_, _)
            | Expr::Str(_, _)
            | Expr::Bool(_, _)
            | Expr::Ident(_, _)
            | Expr::ModuleAccess { .. } => Ok(()),
            Expr::Quantity { .. } | Expr::UnitNumber(..) | Expr::Embed(..) => Ok(()),
            Expr::Cast(e, _)
            | Expr::UnitWrap(_, e, _)
            | Expr::UnitRaw(e, _)
            | Expr::Convert(e, ..) => self.check_expr(e, facts),
            Expr::ForeignBlock { inputs: xs, .. } | Expr::Format(xs, _) => {
                for e in xs {
                    self.check_expr(e, facts)?;
                }
                Ok(())
            }
            Expr::Map(pairs, _) => {
                let (key, value) = match expected {
                    Some(TypeExpr::Named { path, args, .. }) if path == &["Map"] => {
                        (args.first(), args.get(1))
                    }
                    _ => (None, None),
                };
                for (k, v) in pairs {
                    self.check_expected(k, key, facts)?;
                    self.check_expected(v, value, facts)?;
                }
                Ok(())
            }
            Expr::Object { head, body, .. } => {
                self.check_expr(head, facts)?;
                let mut inner = facts.clone();
                self.push_scope();
                let previous = self.in_object_entries;
                self.in_object_entries = true;
                for st in body {
                    self.check_stmt(st, &mut inner)?;
                }
                self.in_object_entries = previous;
                self.pop_scope();
                Ok(())
            }
            Expr::OrMatch {
                expr,
                err_name,
                arms,
                ..
            } => {
                self.check_expr(expr, facts)?;
                let err_ty = self
                    .infer_expr_type(expr)
                    .and_then(|ty| crate::errors_opt::is_result_type(&ty).map(|(_, e)| e.clone()));
                let mut mutated = HashSet::new();
                for arm in arms {
                    let mut arm_facts = facts.clone();
                    self.push_scope();
                    if let Some(err_name) = err_name {
                        self.bind_var(err_name, err_ty.clone());
                    }
                    self.qualify_pattern(&mut arm.pattern, err_ty.as_ref());
                    self.bind_pattern_vars(&arm.pattern, err_ty.as_ref(), true);
                    self.check_match_body(&mut arm.body, &mut arm_facts, &mut mutated, expected)?;
                    self.pop_scope();
                }
                for root in mutated {
                    facts.invalidate(&root);
                }
                Ok(())
            }
            Expr::List(items, _) => {
                let element = match expected {
                    Some(TypeExpr::Named { path, args, .. }) if path == &["List"] => args.first(),
                    _ => None,
                };
                for it in items {
                    self.check_expected(it, element, facts)?;
                }
                Ok(())
            }
            Expr::Field { object, .. } => self.check_expr(object, facts),
            Expr::Index { object, index, .. } => {
                self.check_expr(object, facts)?;
                self.check_expr(index, facts)
            }
            Expr::Range { start, end, .. } => {
                self.check_expr(start, facts)?;
                self.check_expr(end, facts)
            }
            Expr::Unary {
                op: UnaryOp::Neg,
                expr: inner,
                span,
            } => {
                self.check_expected(inner, expected, facts)?;
                if let Some(kind) = self.wide_kind(inner)
                    && !kind.signed()
                {
                    return Err(PhosError::new(
                        self.hl_file,
                        *span,
                        format!("{} hat kein Vorzeichen.", kind.name()),
                    ));
                }
                Ok(())
            }
            Expr::Unary { expr: inner, .. } | Expr::Try { expr: inner, .. } => {
                self.check_expr(inner, facts)
            }
            Expr::Attach {
                expr: inner, kind, ..
            } => {
                self.check_expr(inner, facts)?;
                if *kind == AttachKind::Mut {
                    self.check_writable_projection(inner)?;
                }
                if *kind == AttachKind::Mut
                    && let Some(root) = root_ident(inner)
                {
                    facts.invalidate(&root);
                }
                Ok(())
            }
            Expr::Binary {
                op, left, right, ..
            } => self.check_binary(*op, left, right, expected, facts),
            Expr::OrElse { expr, fallback, .. } => {
                self.check_expr(expr, facts)?;
                let payload = self.fallback_type(expr);
                self.check_expected(fallback, payload.as_ref().or(expected), facts)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let sc_ty = if let Some(e) = scrutinee.as_deref_mut() {
                    self.check_expr(e, facts)?;
                    self.infer_expr_type(e)
                } else {
                    None
                };
                let mut mutated = HashSet::new();
                for arm in arms {
                    if let Pattern::Condition(cond) = &mut arm.pattern {
                        self.check_expr(cond, facts)?;
                    }
                    self.qualify_pattern(&mut arm.pattern, sc_ty.as_ref());
                    let mut arm_facts = facts.clone();
                    self.push_scope();
                    self.bind_pattern_vars(&arm.pattern, sc_ty.as_ref(), true);
                    self.check_match_body(&mut arm.body, &mut arm_facts, &mut mutated, expected)?;
                    self.pop_scope();
                }
                for root in mutated {
                    facts.invalidate(&root);
                }
                Ok(())
            }
            Expr::If {
                branches,
                else_body,
                span,
            } => {
                let mut mutated = HashSet::new();
                let is_mutating = |obj: &Expr, field: &str| self.method_may_mutate(obj, field);
                for (condition, body) in branches.iter() {
                    collect_mutated_roots_expr(condition, &is_mutating, &mut mutated);
                    mutated.extend(collect_mutated_roots(body, &is_mutating));
                }
                mutated.extend(collect_mutated_roots(else_body, &is_mutating));

                let mut fallthrough_facts = facts.clone();
                let mut negated_none_targets = Vec::new();
                let mut branch_types: Vec<(String, Span, IfBranchType)> = Vec::new();

                for (idx, (cond, body)) in branches.iter_mut().enumerate() {
                    self.push_scope();
                    self.apply_optional_targets(&negated_none_targets);
                    self.check_expr(cond, &mut fallthrough_facts)?;
                    let mut branch_facts = fallthrough_facts.clone();
                    self.extract_facts(cond, &mut branch_facts);
                    let not_none = crate::errors_opt::extract_not_none_targets(cond);
                    self.apply_optional_targets(&not_none);
                    self.check_value_block(body, &mut branch_facts, expected)?;
                    let bty = self.classify_if_branch_type(body, *span)?;
                    let bspan = body.last().map_or(*span, stmt_span);
                    let label = if idx == 0 {
                        "if-Zweig".to_string()
                    } else {
                        format!("elseif-Zweig {idx}")
                    };
                    branch_types.push((label, bspan, bty));
                    self.pop_scope();

                    negated_none_targets.extend(crate::errors_opt::extract_is_none_targets(cond));
                    if let Some(neg) = negate_expr(cond) {
                        self.extract_facts(&neg, &mut fallthrough_facts);
                    }
                }

                {
                    let mut else_facts = fallthrough_facts.clone();
                    self.push_scope();
                    self.apply_optional_targets(&negated_none_targets);
                    self.check_value_block(else_body, &mut else_facts, expected)?;
                    let bty = self.classify_if_branch_type(else_body, *span)?;
                    let bspan = else_body.last().map_or(*span, stmt_span);
                    branch_types.push(("else-Zweig".to_string(), bspan, bty));
                    self.pop_scope();
                }

                self.check_if_branch_types(&branch_types)?;

                for v in mutated {
                    facts.invalidate(&v);
                }
                Ok(())
            }
            Expr::Call { callee, args, span } => {
                let call_span = *span;
                self.check_direct_shift_arguments(callee, args)?;
                let param_types = self.lookup_callee_param_types(callee);
                self.check_expr(callee, facts)?;
                for (idx, arg) in args.iter_mut().enumerate() {
                    let expected = param_types
                        .as_ref()
                        .and_then(|params| {
                            if let Some(name) = &arg.name {
                                params.iter().find(|(param, _)| param == name)
                            } else {
                                params.get(idx)
                            }
                        })
                        .and_then(|(_, ty)| ty.as_ref());
                    if let Some(ty) = expected {
                        self.rewrite_prefix_free_variant(&mut arg.value, ty);
                    }
                    self.check_expected(&mut arg.value, expected, facts)?;
                }

                // Check method visibility on known receiver types (import-scoped extensions & Newtype non-inheritance!)
                if let Expr::Field {
                    object,
                    field,
                    inferred_variant: false,
                    ..
                } = callee.as_ref()
                    && let Some(obj_ty) = self.infer_expr_type(object)
                    && let Some(cid) = self.resolve_type_canonical(&obj_ty)
                {
                    let method_found = self.visible_methods.get(&cid).and_then(|m| m.get(field));
                    if method_found.is_none() {
                        if let Some(TypeKindInfo::Newtype { base, .. }) = self.get_type_kind(&cid) {
                            return Err(PhosError::new(
                                self.hl_file,
                                call_span,
                                format!("Unbekannte Methode `{field}` auf Newtype `{}`.", cid.1),
                            )
                            .with_hint(format!(
                                "Newtype `{}` erbt keine Methoden seines Basistyps `{}` — definiere Methoden explizit mit `def {}.{field}(self, ...):` oder greife über `.value` zu.",
                                cid.1,
                                format_type_expr(base),
                                cid.1
                            )));
                        }
                        return Err(PhosError::new(
                            self.hl_file,
                            call_span,
                            format!(
                                "Unbekannte Methode `{field}` auf Typ `{}` in Modul `{}`.",
                                cid.1, self.mod_name
                            ),
                        )
                        .with_hint(
                            "Erweiterungsmethoden auf fremden Typen sind nur sichtbar, wenn das definierende Modul importiert wurde.",
                        ));
                    }
                }

                // Check `where`-Refinements on Newtype or `type ... all:` construction!
                if let Some(cid) = self.resolve_constructor_type(callee) {
                    self.check_where_on_construction(&cid, args, call_span, facts)?;
                }

                if let Expr::Field { object, field, .. } = callee.as_ref()
                    && self.method_may_mutate(object, field)
                    && let Some(root) = root_ident(object)
                {
                    facts.invalidate(&root);
                }
                Ok(())
            }
        }
    }

    fn check_value_block(
        &mut self,
        body: &mut [Stmt],
        facts: &mut FactEnv,
        expected: Option<&TypeExpr>,
    ) -> Result<(), PhosError> {
        if let Some((Stmt::Expr { expr, .. }, stmts)) = body.split_last_mut() {
            self.check_stmts(stmts, facts)?;
            self.check_expected(expr, expected, facts)
        } else {
            self.check_stmts(body, facts)
        }
    }

    fn check_match_body(
        &mut self,
        body: &mut MatchBody,
        facts: &mut FactEnv,
        mutated: &mut HashSet<String>,
        expected: Option<&TypeExpr>,
    ) -> Result<(), PhosError> {
        let is_mutating = |obj: &Expr, field: &str| self.method_may_mutate(obj, field);
        match body {
            MatchBody::Expr(expr) => {
                collect_mutated_roots_expr(expr, &is_mutating, mutated);
                self.check_expected(expr, expected, facts)
            }
            MatchBody::Block(stmts) => {
                mutated.extend(collect_mutated_roots(stmts, &is_mutating));
                self.check_value_block(stmts, facts, expected)
            }
        }
    }

    fn method_may_mutate(&self, object: &Expr, field: &str) -> bool {
        let mutates =
            |method: &MethodEntry| matches!(method.self_mode, SelfMode::Mut | SelfMode::Take);
        if let Some(cid) = self
            .infer_expr_type(object)
            .and_then(|ty| self.resolve_type_canonical(&ty))
        {
            return self
                .visible_methods
                .get(&cid)
                .and_then(|methods| methods.get(field))
                .is_some_and(mutates);
        }
        self.visible_methods
            .values()
            .filter_map(|methods| methods.get(field))
            .any(mutates)
    }

    fn resolve_constructor_type(&self, callee: &Expr) -> Option<CanonicalTypeId> {
        match callee {
            Expr::Ident(name, _) => {
                if self.info.defined_types.contains_key(name) {
                    return Some((self.mod_name.to_string(), name.clone()));
                }
                if let Some((src_mod, src_sym)) = self.info.imported_symbols.get(name) {
                    return resolve_canonical_in_deps(src_mod, src_sym, self.dep_infos);
                }
                None
            }
            Expr::ModuleAccess { module, member, .. } => {
                resolve_canonical_in_deps(module, member, self.dep_infos)
            }
            _ => None,
        }
    }

    fn check_where_on_construction(
        &self,
        cid: &CanonicalTypeId,
        args: &[CallArg],
        span: Span,
        facts: &FactEnv,
    ) -> Result<(), PhosError> {
        let Some(kind) = self.get_type_kind(cid) else {
            return Ok(());
        };
        match kind {
            TypeKindInfo::Newtype {
                where_clause: Some(clause),
                ..
            } => {
                if args.len() != 1 {
                    return Err(PhosError::new(
                        self.hl_file,
                        span,
                        format!(
                            "Konstruktor `{}` erwartet genau 1 Argument (gefunden: {}).",
                            cid.1,
                            args.len()
                        ),
                    ));
                }
                let mut subst = HashMap::new();
                subst.insert("self".to_string(), args[0].value.clone());
                let instantiated = substitute_expr(clause, &subst);
                self.verify_where_clause(&cid.1, clause, &instantiated, span, facts)
            }
            TypeKindInfo::All {
                fields,
                where_clauses,
                ..
            } if !where_clauses.is_empty() => {
                let mut subst = HashMap::new();
                for (idx, arg) in args.iter().enumerate() {
                    if let Some(fname) = &arg.name {
                        subst.insert(fname.clone(), arg.value.clone());
                    } else if let Some((fname, _)) = fields.get(idx) {
                        subst.insert(fname.clone(), arg.value.clone());
                    }
                }
                for clause in where_clauses {
                    let instantiated = substitute_expr(clause, &subst);
                    self.verify_where_clause(&cid.1, clause, &instantiated, span, facts)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn verify_where_clause(
        &self,
        type_name: &str,
        raw_clause: &Expr,
        instantiated: &Expr,
        span: Span,
        facts: &FactEnv,
    ) -> Result<(), PhosError> {
        // 1. Try compile-time constant evaluation (0 runtime overhead!)
        if let Some(ConstVal::Bool(res)) = self.eval_const(instantiated, facts) {
            if res {
                return Ok(());
            }
            return Err(PhosError::new(
                self.hl_file,
                span,
                format!(
                    "Regel-Verletzung für Typ `{type_name}`: Bedingung `{}` ist zur Compile-Zeit nicht erfüllt.",
                    format_expr(raw_clause)
                ),
            ));
        }

        // 2. Otherwise require visible flow-sensitive proof (guard without intervening mutation!)
        if self.proves_expr(instantiated, facts) {
            return Ok(());
        }

        Err(PhosError::new(
            self.hl_file,
            span,
            format!(
                "Ungesicherte Konstruktion von `{type_name}`: `where`-Regel `{}` ist hier nicht nachgewiesen.",
                format_expr(raw_clause)
            ),
        )
        .with_hint(format!(
            "Prüfe die Werte vorher mit einem sichtbaren `if`-Guard für `{}` und ändere die Variable dazwischen nicht.",
            format_expr(instantiated)
        )))
    }

    fn proves_expr(&self, expr: &Expr, facts: &FactEnv) -> bool {
        if let Some(ConstVal::Bool(b)) = self.eval_const(expr, facts) {
            return b;
        }
        match expr {
            Expr::Binary {
                op: BinaryOp::And,
                left,
                right,
                ..
            } => self.proves_expr(left, facts) && self.proves_expr(right, facts),
            Expr::Binary {
                op: BinaryOp::Or,
                left,
                right,
                ..
            } => self.proves_expr(left, facts) || self.proves_expr(right, facts),
            Expr::Binary {
                op: BinaryOp::In,
                left,
                right,
                ..
            } => {
                // Case 1: `x in lo..=hi` or `x in lo..hi`
                if let Expr::Range {
                    start,
                    end,
                    inclusive,
                    ..
                } = right.as_ref()
                {
                    let lo_check = Expr::Binary {
                        op: BinaryOp::Ge,
                        left: left.clone(),
                        right: start.clone(),
                        span: expr.span(),
                    };
                    let hi_check = Expr::Binary {
                        op: if *inclusive {
                            BinaryOp::Le
                        } else {
                            BinaryOp::Lt
                        },
                        left: left.clone(),
                        right: end.clone(),
                        span: expr.span(),
                    };
                    return self.proves_expr(&lo_check, facts)
                        && self.proves_expr(&hi_check, facts);
                }
                // Case 2: `Permissions.Write in rights`
                if let Some(ConstVal::Flags(cid, needed)) = self.eval_const(left, facts)
                    && let Some(var) = value_ident(right)
                {
                    for f in &facts.facts {
                        if let Fact::HasFlags(v, fcid, known) = f
                            && v == var
                            && fcid == &cid
                            && (known & needed) == needed
                        {
                            return true;
                        }
                    }
                }
                false
            }
            Expr::Binary {
                op, left, right, ..
            } if matches!(
                op,
                BinaryOp::Ge | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Lt | BinaryOp::Eq
            ) =>
            {
                // Modulo check: `var % m == r`
                if *op == BinaryOp::Eq
                    && let Expr::Binary {
                        op: BinaryOp::Rem,
                        left: rem_l,
                        right: rem_r,
                        ..
                    } = left.as_ref()
                    && let Expr::Ident(var, _) = rem_l.as_ref()
                    && let Some(ConstVal::Int(m)) = self.eval_const(rem_r, facts)
                    && let Some(ConstVal::Int(r)) = self.eval_const(right, facts)
                {
                    return facts
                        .facts
                        .iter()
                        .any(|f| matches!(f, Fact::IntRemEq(v, fm, fr) if v == var && *fm == m && *fr == r));
                }

                // Variable vs Constant
                if let Some(var) = value_ident(left)
                    && let Some(cv) = self.eval_const(right, facts)
                {
                    return proves_var_cmp_const(var, *op, &cv, facts);
                }
                if let Some(var) = value_ident(right)
                    && let Some(cv) = self.eval_const(left, facts)
                {
                    return proves_var_cmp_const(var, flip_cmp(*op), &cv, facts);
                }

                // Variable vs Variable (e.g. `begin <= end`)
                if let (Some(a), Some(b)) = (value_ident(left), value_ident(right)) {
                    return proves_var_cmp_var(a, *op, b, facts);
                }

                false
            }
            Expr::Call { callee, args, .. } => {
                if let Some(fname) = callee_name(callee) {
                    let arg_vars: Option<Vec<String>> = args
                        .iter()
                        .map(|a| value_ident(&a.value).map(|s| s.to_string()))
                        .collect();
                    if let Some(av) = arg_vars {
                        return facts.facts.iter().any(
                            |f| matches!(f, Fact::PredTrue(p, pa) if p == &fname && pa == &av),
                        );
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn extract_facts(&self, cond: &Expr, facts: &mut FactEnv) {
        match cond {
            Expr::Binary {
                op: BinaryOp::And,
                left,
                right,
                ..
            } => {
                self.extract_facts(left, facts);
                self.extract_facts(right, facts);
            }
            Expr::Binary {
                op: BinaryOp::In,
                left,
                right,
                ..
            } => {
                if let Expr::Range {
                    start,
                    end,
                    inclusive,
                    ..
                } = right.as_ref()
                {
                    let lo = Expr::Binary {
                        op: BinaryOp::Ge,
                        left: left.clone(),
                        right: start.clone(),
                        span: cond.span(),
                    };
                    let hi = Expr::Binary {
                        op: if *inclusive {
                            BinaryOp::Le
                        } else {
                            BinaryOp::Lt
                        },
                        left: left.clone(),
                        right: end.clone(),
                        span: cond.span(),
                    };
                    self.extract_facts(&lo, facts);
                    self.extract_facts(&hi, facts);
                } else if let Some(ConstVal::Flags(cid, bits)) = self.eval_const(left, facts)
                    && let Expr::Ident(var, _) = right.as_ref()
                {
                    facts.add_flag_bits(var, &cid, bits);
                }
            }
            Expr::Binary {
                op, left, right, ..
            } if matches!(
                op,
                BinaryOp::Ge | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Lt | BinaryOp::Eq
            ) =>
            {
                if *op == BinaryOp::Eq
                    && let Expr::Binary {
                        op: BinaryOp::Rem,
                        left: rem_l,
                        right: rem_r,
                        ..
                    } = left.as_ref()
                    && let Expr::Ident(var, _) = rem_l.as_ref()
                    && let Some(ConstVal::Int(m)) = self.eval_const(rem_r, facts)
                    && let Some(ConstVal::Int(r)) = self.eval_const(right, facts)
                {
                    facts.facts.push(Fact::IntRemEq(var.clone(), m, r));
                    return;
                }
                if let Expr::Ident(var, _) = left.as_ref()
                    && let Some(cv) = self.eval_const(right, facts)
                {
                    add_var_cmp_const_fact(var, *op, &cv, facts);
                    return;
                }
                if let Expr::Ident(var, _) = right.as_ref()
                    && let Some(cv) = self.eval_const(left, facts)
                {
                    add_var_cmp_const_fact(var, flip_cmp(*op), &cv, facts);
                    return;
                }
                if let (Expr::Ident(a, _), Expr::Ident(b, _)) = (left.as_ref(), right.as_ref()) {
                    match op {
                        BinaryOp::Lt => {
                            facts
                                .facts
                                .push(Fact::VarRel(a.clone(), RelOp::Lt, b.clone()));
                        }
                        BinaryOp::Le => {
                            facts
                                .facts
                                .push(Fact::VarRel(a.clone(), RelOp::Le, b.clone()));
                        }
                        BinaryOp::Gt => {
                            facts
                                .facts
                                .push(Fact::VarRel(b.clone(), RelOp::Lt, a.clone()));
                        }
                        BinaryOp::Ge => {
                            facts
                                .facts
                                .push(Fact::VarRel(b.clone(), RelOp::Le, a.clone()));
                        }
                        BinaryOp::Eq => {
                            facts
                                .facts
                                .push(Fact::VarRel(a.clone(), RelOp::Eq, b.clone()));
                        }
                        _ => {}
                    }
                }
            }
            Expr::Call { callee, args, .. } => {
                if let Some(fname) = callee_name(callee) {
                    let arg_vars: Option<Vec<String>> = args
                        .iter()
                        .map(|a| match &a.value {
                            Expr::Ident(n, _) => Some(n.clone()),
                            _ => None,
                        })
                        .collect();
                    if let Some(av) = arg_vars {
                        facts.facts.push(Fact::PredTrue(fname, av));
                    }
                }
            }
            _ => {}
        }
    }

    fn eval_const(&self, expr: &Expr, facts: &FactEnv) -> Option<ConstVal> {
        let mut steps = 0usize;
        self.eval_const_inner(expr, &facts.const_vals, &mut steps)
    }

    fn eval_const_inner(
        &self,
        expr: &Expr,
        env: &HashMap<String, ConstVal>,
        steps: &mut usize,
    ) -> Option<ConstVal> {
        *steps += 1;
        if *steps > 10_000 {
            return None;
        }
        match expr {
            Expr::Int(v, _) => Some(ConstVal::Int(i64::try_from(*v).ok()?)),
            Expr::Float(v, _) => Some(ConstVal::Float(v.native)),
            Expr::Str(s, _) => Some(ConstVal::Str(s.clone())),
            Expr::Bool(b, _) => Some(ConstVal::Bool(*b)),
            Expr::Ident(n, _) => env.get(n).cloned(),
            Expr::List(items, _) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.eval_const_inner(it, env, steps)?);
                }
                Some(ConstVal::List(out))
            }
            Expr::Attach { expr, .. } => self.eval_const_inner(expr, env, steps),
            Expr::Field { object, field, .. } => {
                // `Permissions.Write` or `mod:Permissions.Write`
                let cid = match object.as_ref() {
                    Expr::Ident(ty_name, _) if self.lookup_var_type(ty_name).is_none() => {
                        if self.info.defined_types.contains_key(ty_name) {
                            Some((self.mod_name.to_string(), ty_name.clone()))
                        } else if let Some((sm, ss)) = self.info.imported_symbols.get(ty_name) {
                            resolve_canonical_in_deps(sm, ss, self.dep_infos)
                        } else {
                            None
                        }
                    }
                    Expr::ModuleAccess { module, member, .. } => {
                        resolve_canonical_in_deps(module, member, self.dep_infos)
                    }
                    _ => None,
                };
                if let Some(cid) = cid
                    && let Some(TypeKindInfo::Any { flag_bits }) = self.get_type_kind(&cid)
                    && let Some(&bits) = flag_bits.get(field)
                {
                    return Some(ConstVal::Flags(cid, bits));
                }
                None
            }
            Expr::Unary { op, expr, .. } => {
                let v = self.eval_const_inner(expr, env, steps)?;
                match (op, v) {
                    (UnaryOp::Neg, ConstVal::Int(n)) => Some(ConstVal::Int(n.checked_neg()?)),
                    (UnaryOp::Neg, ConstVal::Float(f)) => Some(ConstVal::Float(-f)),
                    (UnaryOp::Not, ConstVal::Bool(b)) => Some(ConstVal::Bool(!b)),
                    _ => None,
                }
            }
            Expr::Binary {
                op: BinaryOp::In | BinaryOp::NotIn,
                left,
                right,
                ..
            } => {
                let negate = matches!(
                    expr,
                    Expr::Binary {
                        op: BinaryOp::NotIn,
                        ..
                    }
                );
                let l = self.eval_const_inner(left, env, steps)?;
                let res = if let Expr::Range {
                    start,
                    end,
                    inclusive,
                    ..
                } = right.as_ref()
                {
                    let s = self.eval_const_inner(start, env, steps)?;
                    let e = self.eval_const_inner(end, env, steps)?;
                    match (l, s, e) {
                        (ConstVal::Int(v), ConstVal::Int(lo), ConstVal::Int(hi)) => {
                            if *inclusive {
                                v >= lo && v <= hi
                            } else {
                                v >= lo && v < hi
                            }
                        }
                        (ConstVal::Float(v), ConstVal::Float(lo), ConstVal::Float(hi)) => {
                            if *inclusive {
                                v >= lo && v <= hi
                            } else {
                                v >= lo && v < hi
                            }
                        }
                        _ => return None,
                    }
                } else {
                    let r = self.eval_const_inner(right, env, steps)?;
                    match (l, r) {
                        (ConstVal::Flags(c1, b1), ConstVal::Flags(c2, b2)) if c1 == c2 => {
                            (b2 & b1) == b1
                        }
                        (item, ConstVal::List(items)) => items.contains(&item),
                        _ => return None,
                    }
                };
                Some(ConstVal::Bool(if negate { !res } else { res }))
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                let l = self.eval_const_inner(left, env, steps)?;
                // Short-circuit `and` / `or`
                if *op == BinaryOp::And
                    && let ConstVal::Bool(false) = l
                {
                    return Some(ConstVal::Bool(false));
                }
                if *op == BinaryOp::Or
                    && let ConstVal::Bool(true) = l
                {
                    return Some(ConstVal::Bool(true));
                }
                let r = self.eval_const_inner(right, env, steps)?;
                eval_binary_const(*op, l, r)
            }
            Expr::Call { callee, args, .. } => {
                // Builtin `len(...)`
                if let Expr::Ident(name, _) = callee.as_ref()
                    && name == "len"
                    && args.len() == 1
                {
                    let v = self.eval_const_inner(&args[0].value, env, steps)?;
                    return match v {
                        ConstVal::Str(s) => Some(ConstVal::Int(s.chars().count() as i64)),
                        ConstVal::List(l) => Some(ConstVal::Int(l.len() as i64)),
                        _ => None,
                    };
                }
                // Pure Phos function (e.g. `is_hex(code)`)
                let pure_fn = match callee.as_ref() {
                    Expr::Ident(name, _) => self.info.pure_fns.get(name),
                    Expr::ModuleAccess { module, member, .. } => self
                        .dep_infos
                        .get(module)
                        .and_then(|d| d.pure_fns.get(member)),
                    _ => None,
                };
                if let Some(func) = pure_fn
                    && func.params.len() == args.len()
                {
                    let mut fn_env = HashMap::new();
                    for (p, a) in func.params.iter().zip(args.iter()) {
                        let av = self.eval_const_inner(&a.value, env, steps)?;
                        fn_env.insert(p.name.clone(), av);
                    }
                    return self.eval_pure_stmts(&func.body, &mut fn_env, steps);
                }
                None
            }
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                for (cond, body) in branches {
                    if let Some(ConstVal::Bool(matched)) = self.eval_const_inner(cond, env, steps) {
                        if matched {
                            return match body.as_slice() {
                                [Stmt::Expr { expr, .. }] => {
                                    self.eval_const_inner(expr, env, steps)
                                }
                                _ => None,
                            };
                        }
                    } else {
                        return None;
                    }
                }
                match else_body.as_slice() {
                    [Stmt::Expr { expr, .. }] => self.eval_const_inner(expr, env, steps),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn eval_pure_stmts(
        &self,
        stmts: &[Stmt],
        env: &mut HashMap<String, ConstVal>,
        steps: &mut usize,
    ) -> Option<ConstVal> {
        for s in stmts {
            *steps += 1;
            if *steps > 10_000 {
                return None;
            }
            match s {
                Stmt::Bind { name, value, .. } => {
                    let v = self.eval_const_inner(value, env, steps)?;
                    env.insert(name.clone(), v);
                }
                Stmt::Assign {
                    target: Expr::Ident(name, _),
                    value,
                    ..
                } => {
                    let v = self.eval_const_inner(value, env, steps)?;
                    env.insert(name.clone(), v);
                }
                Stmt::Return { value: Some(v), .. } => {
                    return self.eval_const_inner(v, env, steps);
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
                    let mut matched = false;
                    for (c, b) in branches {
                        if let Some(ConstVal::Bool(true)) = self.eval_const_inner(c, env, steps) {
                            matched = true;
                            if let Some(ret) = self.eval_pure_stmts(b, env, steps) {
                                return Some(ret);
                            }
                            break;
                        }
                    }
                    if !matched
                        && let Some(eb) = else_body
                        && let Some(ret) = self.eval_pure_stmts(eb, env, steps)
                    {
                        return Some(ret);
                    }
                }
                _ => return None,
            }
        }
        None
    }

    fn infer_expr_type(&self, expr: &Expr) -> Option<TypeExpr> {
        if let Some(target) = crate::errors_opt::SmartCastTarget::from_expr(expr)
            && let Some(inner) = self.lookup_smart_cast(&target)
        {
            return Some(inner);
        }
        let sp = expr.span();
        match expr {
            Expr::WideNumber(literal, span) => literal.ty(*span),
            Expr::Int(_, _) => Some(TypeExpr::Named {
                path: vec!["Int".to_string()],
                args: vec![],
                span: sp,
            }),
            Expr::Float(_, _) => Some(TypeExpr::Named {
                path: vec!["Float".to_string()],
                args: vec![],
                span: sp,
            }),
            Expr::Str(_, _) | Expr::Format(..) => Some(TypeExpr::Named {
                path: vec!["Str".to_string()],
                args: vec![],
                span: sp,
            }),
            Expr::Bool(_, _) => Some(TypeExpr::Named {
                path: vec!["Bool".to_string()],
                args: vec![],
                span: sp,
            }),
            Expr::Ident(n, _) => {
                if let Some(t) = self.lookup_var_type(n) {
                    return Some(t);
                }
                if let Some((module, symbol)) = self.info.imported_symbols.get(n)
                    && let Some(ty) = self.dep_infos.get(module)?.const_types.get(symbol)
                {
                    return Some(ty.clone());
                }
                // Empty signal type used as value (`Shutdown`)
                if let Some(TypeKindInfo::All { is_empty: true, .. }) =
                    self.info.defined_types.get(n)
                {
                    return Some(TypeExpr::Named {
                        path: vec![n.clone()],
                        args: vec![],
                        span: sp,
                    });
                }
                if let Some((sm, ss)) = self.info.imported_symbols.get(n)
                    && let Some(cid) = resolve_canonical_in_deps(sm, ss, self.dep_infos)
                    && let Some(TypeKindInfo::All { is_empty: true, .. }) = self.get_type_kind(&cid)
                {
                    return Some(TypeExpr::Named {
                        path: vec![n.clone()],
                        args: vec![],
                        span: sp,
                    });
                }
                None
            }
            Expr::ModuleAccess { module, member, .. } => {
                self.dep_infos.get(module)?.const_types.get(member).cloned()
            }
            Expr::Match { arms, .. } => arms.iter().find_map(|arm| match &arm.body {
                MatchBody::Expr(value) => self.infer_expr_type(value),
                MatchBody::Block(stmts) => match stmts.last()? {
                    Stmt::Expr { expr, .. } => self.infer_expr_type(expr),
                    _ => None,
                },
            }),
            Expr::Map(pairs, span) => {
                let (key, value) = pairs.first()?;
                Some(TypeExpr::Named {
                    path: vec!["Map".into()],
                    args: vec![self.infer_expr_type(key)?, self.infer_expr_type(value)?],
                    span: *span,
                })
            }
            Expr::List(items, _) => {
                let inner = items.first().and_then(|i| self.infer_expr_type(i));
                Some(TypeExpr::Named {
                    path: vec!["List".to_string()],
                    args: inner.into_iter().collect(),
                    span: sp,
                })
            }
            Expr::Index { object, index, .. } => {
                self.infer_expr_type(object)?.sequence_index_type(index, sp)
            }
            Expr::Attach { expr, .. } => self.infer_expr_type(expr),
            Expr::ForeignBlock { ret, .. } => ret.clone(),
            Expr::Field {
                object,
                field,
                inferred_variant,
                ..
            } => {
                // `Color.Black` / `Permissions.Read`
                if let Some(ty) = self.static_receiver_type(object, *inferred_variant)
                    && let Some(cid) = self.resolve_type_canonical(&ty)
                    && matches!(
                        self.get_type_kind(&cid),
                        Some(TypeKindInfo::One { .. } | TypeKindInfo::Any { .. })
                    )
                {
                    return Some(ty);
                }
                // Field access on known `all` / `newtype`
                if let Some(obj_ty) = self.infer_expr_type(object)
                    && let Some(cid) = self.resolve_type_canonical(&obj_ty)
                {
                    match self.get_type_kind(&cid) {
                        Some(TypeKindInfo::All { fields, .. }) => {
                            return fields
                                .iter()
                                .find(|(fn_, _)| fn_ == field)
                                .map(|(_, t)| t.clone());
                        }
                        Some(TypeKindInfo::Newtype { base, .. }) if field == "value" => {
                            return Some(base.clone());
                        }
                        _ => {}
                    }
                }
                None
            }
            Expr::Call { callee, args, .. } => {
                // Constructor of `all` or `newtype`
                if let Some(cid) = self.resolve_constructor_type(callee) {
                    return Some(TypeExpr::Named {
                        path: if cid.0 == self.mod_name {
                            vec![cid.1]
                        } else {
                            vec![cid.0, cid.1]
                        },
                        args: vec![],
                        span: sp,
                    });
                }
                // Variant constructor `Color.Rgb(...)` or `mod:Color.Rgb(...)`
                if let Expr::Field {
                    object,
                    field,
                    inferred_variant,
                    ..
                } = callee.as_ref()
                {
                    if let Some(ty) = self.static_receiver_type(object, *inferred_variant)
                        && let Some(cid) = self.resolve_type_canonical(&ty)
                    {
                        if let Some(TypeKindInfo::One { variants }) = self.get_type_kind(&cid)
                            && variants.iter().any(|(vn, _)| vn == field)
                        {
                            return Some(ty);
                        }
                        if let Some(m) = self.visible_methods.get(&cid).and_then(|ms| ms.get(field))
                        {
                            return m.ret.clone();
                        }
                    }
                    // Method call `obj.method(...)`
                    if let Some(obj_ty) = self.infer_expr_type(object)
                        && let Some(cid) = self.resolve_type_canonical(&obj_ty)
                        && let Some(m) = self.visible_methods.get(&cid).and_then(|ms| ms.get(field))
                    {
                        return m.ret.clone();
                    }
                }
                let sig = self.free_function_signature(callee)?;
                Some(crate::copyability::call_result(
                    sig.ret.as_ref()?,
                    &sig.generics,
                    sig.params.iter().map(|(_, ty)| ty.as_ref()),
                    args,
                    |expr| self.infer_expr_type(expr),
                ))
            }
            Expr::Unary { op, expr, .. } => match op {
                UnaryOp::Not => Some(TypeExpr::Named {
                    path: vec!["Bool".to_string()],
                    args: vec![],
                    span: sp,
                }),
                UnaryOp::Neg => self.infer_expr_type(expr),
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
                | BinaryOp::Or => Some(TypeExpr::Named {
                    path: vec!["Bool".to_string()],
                    args: vec![],
                    span: sp,
                }),
                BinaryOp::Div => self
                    .wide_kind(left)
                    .or_else(|| self.wide_kind(right))
                    .filter(|k| k.fractional())
                    .map(|kind| kind.ty(sp))
                    .or_else(|| {
                        Some(TypeExpr::Named {
                            path: vec!["Float".to_string()],
                            args: vec![],
                            span: sp,
                        })
                    }),
                _ => {
                    let lhs = self.infer_expr_type(left);
                    // A generic call can need the operand width before its argument
                    // has been checked and the left literal has acquired a type.
                    if wide::same_width(*op)
                        && lhs.as_ref().and_then(WideNumberKind::from_type).is_none()
                        && let Some(rhs) = self.infer_expr_type(right)
                        && WideNumberKind::from_type(&rhs).is_some()
                    {
                        return Some(rhs);
                    }
                    lhs
                }
            },
            Expr::OrElse { expr, fallback, .. } => self
                .fallback_type(expr)
                .or_else(|| self.infer_expr_type(fallback)),
            Expr::If {
                branches,
                else_body,
                ..
            } => self.infer_if_expr_type(branches, else_body, sp),
            _ => None,
        }
    }

    fn fallback_type(&self, expr: &Expr) -> Option<TypeExpr> {
        let ty = self.infer_expr_type(expr)?;
        crate::errors_opt::is_optional_type(&ty)
            .or_else(|| crate::errors_opt::is_result_type(&ty).map(|(ok, _)| ok))
            .cloned()
    }

    fn free_function_signature(&self, callee: &Expr) -> Option<&FnSigInfo> {
        let (module, member) = match callee {
            Expr::Ident(name, _) => {
                if let Some(sig) = self.info.fn_sigs.get(name) {
                    return Some(sig);
                }
                let (module, member) = self.info.imported_symbols.get(name)?;
                (module, member)
            }
            Expr::ModuleAccess { module, member, .. } => (module, member),
            _ => return None,
        };
        self.dep_infos.get(module)?.fn_sigs.get(member)
    }

    fn is_known_void_call(&self, expr: &Expr) -> bool {
        let Expr::Call { callee, .. } = expr else {
            return false;
        };
        match callee.as_ref() {
            Expr::Ident(name, _) if name == "print" => true,
            Expr::Ident(..) | Expr::ModuleAccess { .. } => self
                .free_function_signature(callee)
                .is_some_and(|sig| sig.ret.is_none()),
            Expr::Field { object, field, .. } => {
                if let Some(obj_ty) = self.infer_expr_type(object)
                    && let Some(cid) = self.resolve_type_canonical(&obj_ty)
                    && let Some(m) = self.visible_methods.get(&cid).and_then(|ms| ms.get(field))
                {
                    return m.ret.is_none();
                }
                false
            }
            _ => false,
        }
    }

    fn classify_if_branch_type(
        &self,
        body: &[Stmt],
        fallback_span: Span,
    ) -> Result<IfBranchType, PhosError> {
        if always_terminates(body) {
            return Ok(IfBranchType::Diverges);
        }
        match body.last() {
            Some(Stmt::Expr { expr, span }) => {
                if crate::errors_opt::is_none_literal(expr) {
                    return Ok(IfBranchType::NoneLit(*span));
                }
                if self.is_known_void_call(expr) {
                    return Ok(IfBranchType::Void(*span));
                }
                if let Some(ty) = self.infer_expr_type(expr) {
                    Ok(IfBranchType::Concrete(ty, is_numeric_literal_expr(expr)))
                } else {
                    Ok(IfBranchType::Unknown)
                }
            }
            Some(Stmt::Return { .. } | Stmt::Break { .. } | Stmt::Continue { .. }) => {
                Ok(IfBranchType::Diverges)
            }
            other => {
                let sp = other.map_or(fallback_span, stmt_span);
                Err(PhosError::new(
                    self.hl_file,
                    sp,
                    "Jeder Zweig eines `if`-Ausdrucks muss einen Wert liefern oder den Block verlassen.",
                ))
            }
        }
    }

    fn check_if_branch_types(
        &self,
        branches: &[(String, Span, IfBranchType)],
    ) -> Result<(), PhosError> {
        let mut expected: Option<(String, IfBranchType)> = None;
        for (label, span, bty) in branches {
            match bty {
                IfBranchType::Diverges | IfBranchType::Unknown => continue,
                IfBranchType::Void(vspan) => {
                    return Err(PhosError::new(
                        self.hl_file,
                        *vspan,
                        format!("Der {label} eines `if`-Ausdrucks liefert keinen Wert."),
                    ));
                }
                _ => {}
            }
            match expected.take() {
                None => expected = Some((label.clone(), bty.clone())),
                Some((first_label, cur)) => match self.unify_if_types(&cur, bty) {
                    Some(unified) => expected = Some((first_label, unified)),
                    None => {
                        return Err(PhosError::new(
                            self.hl_file,
                            *span,
                            format!(
                                "Unterschiedliche Ergebnistypen im `if`-Ausdruck: {first_label} liefert `{}`, {label} liefert `{}`.",
                                describe_if_branch_type(&cur),
                                describe_if_branch_type(bty)
                            ),
                        )
                        .with_hint("Alle Zweige eines `if`-Ausdrucks müssen denselben Ergebnistyp liefern."));
                    }
                },
            }
        }
        Ok(())
    }

    fn unify_if_types(&self, a: &IfBranchType, b: &IfBranchType) -> Option<IfBranchType> {
        match (a, b) {
            (IfBranchType::Diverges, x) | (x, IfBranchType::Diverges) => Some(x.clone()),
            (IfBranchType::Unknown, x) | (x, IfBranchType::Unknown) => Some(x.clone()),
            (IfBranchType::NoneLit(s), IfBranchType::NoneLit(_)) => Some(IfBranchType::NoneLit(*s)),
            (IfBranchType::NoneLit(s), IfBranchType::Concrete(ty, _))
            | (IfBranchType::Concrete(ty, _), IfBranchType::NoneLit(s)) => {
                if crate::errors_opt::is_optional_type(ty).is_some() {
                    Some(IfBranchType::Concrete(ty.clone(), false))
                } else {
                    Some(IfBranchType::Concrete(
                        TypeExpr::Optional {
                            inner: Box::new(ty.clone()),
                            span: *s,
                        },
                        false,
                    ))
                }
            }
            (IfBranchType::Concrete(t1, lit1), IfBranchType::Concrete(t2, lit2)) => {
                if self.types_match(t1, t2) {
                    return Some(IfBranchType::Concrete(
                        if *lit1 && !*lit2 {
                            t2.clone()
                        } else {
                            t1.clone()
                        },
                        *lit1 && *lit2,
                    ));
                }
                if let Some(inner) = crate::errors_opt::is_optional_type(t1)
                    && self.types_match(inner, t2)
                {
                    return Some(IfBranchType::Concrete(t1.clone(), false));
                }
                if let Some(inner) = crate::errors_opt::is_optional_type(t2)
                    && self.types_match(t1, inner)
                {
                    return Some(IfBranchType::Concrete(t2.clone(), false));
                }
                if *lit1 && literal_fits_type(t1, t2) {
                    return Some(IfBranchType::Concrete(t2.clone(), false));
                }
                if *lit2 && literal_fits_type(t2, t1) {
                    return Some(IfBranchType::Concrete(t1.clone(), false));
                }
                None
            }
            _ => None,
        }
    }

    fn types_match(&self, a: &TypeExpr, b: &TypeExpr) -> bool {
        match (a, b) {
            (TypeExpr::Optional { inner: i1, .. }, TypeExpr::Optional { inner: i2, .. }) => {
                self.types_match(i1, i2)
            }
            (
                TypeExpr::FnType {
                    params: p1,
                    ret: r1,
                    ..
                },
                TypeExpr::FnType {
                    params: p2,
                    ret: r2,
                    ..
                },
            ) => {
                p1.len() == p2.len()
                    && p1.iter().zip(p2).all(|(x, y)| self.types_match(x, y))
                    && match (r1, r2) {
                        (Some(x), Some(y)) => self.types_match(x, y),
                        (None, None) => true,
                        _ => false,
                    }
            }
            (
                TypeExpr::Named {
                    path: p1, args: a1, ..
                },
                TypeExpr::Named {
                    path: p2, args: a2, ..
                },
            ) => {
                if a1.len() != a2.len() || !a1.iter().zip(a2).all(|(x, y)| self.types_match(x, y)) {
                    return false;
                }
                if let (Some(c1), Some(c2)) = (
                    self.resolve_type_canonical(a),
                    self.resolve_type_canonical(b),
                ) {
                    return c1 == c2;
                }
                if p1.len() == 1 && p2.len() == 1 {
                    return normalize_builtin_type_name(&p1[0])
                        == normalize_builtin_type_name(&p2[0]);
                }
                p1 == p2
            }
            _ => false,
        }
    }

    fn infer_if_expr_type(
        &self,
        branches: &[(Expr, Vec<Stmt>)],
        else_body: &[Stmt],
        span: Span,
    ) -> Option<TypeExpr> {
        let mut saw_none = false;
        let mut found: Option<TypeExpr> = None;
        let mut negated_none: Vec<crate::errors_opt::SmartCastTarget> = Vec::new();

        for (cond, body) in branches {
            let mut active = negated_none.clone();
            active.extend(crate::errors_opt::extract_not_none_targets(cond));
            if let Some(Stmt::Expr { expr, .. }) = body.last() {
                if crate::errors_opt::is_none_literal(expr) {
                    saw_none = true;
                } else if let Some(t) = self.infer_tail_with_narrowing(expr, &active)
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
            } else if let Some(t) = self.infer_tail_with_narrowing(expr, &negated_none)
                && found.is_none()
            {
                found = Some(t);
            }
        }
        match (found, saw_none) {
            (Some(t), true) if crate::errors_opt::is_optional_type(&t).is_none() => {
                Some(TypeExpr::Optional {
                    inner: Box::new(t),
                    span,
                })
            }
            (Some(t), _) => Some(t),
            _ => None,
        }
    }

    fn infer_tail_with_narrowing(
        &self,
        expr: &Expr,
        narrowed: &[crate::errors_opt::SmartCastTarget],
    ) -> Option<TypeExpr> {
        if let Some(target) = crate::errors_opt::SmartCastTarget::from_expr(expr)
            && narrowed.contains(&target)
            && let Some(raw_ty) = self.lookup_target_raw_type(&target)
            && let Some(inner) = crate::errors_opt::is_optional_type(&raw_ty)
        {
            return Some(inner.clone());
        }
        self.infer_expr_type(expr)
    }

    fn is_float_expr(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Float(_, _) => true,
            Expr::Unary { expr, .. } => self.is_float_expr(expr),
            _ => self
                .infer_expr_type(expr)
                .is_some_and(|t| is_type_float(&t, self.info, self.dep_infos)),
        }
    }

    fn lookup_callee_param_types(&self, callee: &Expr) -> Option<Vec<(String, Option<TypeExpr>)>> {
        // Constructor of `all` or `newtype`
        if let Some(cid) = self.resolve_constructor_type(callee) {
            return match self.get_type_kind(&cid) {
                Some(TypeKindInfo::All { fields, .. }) => Some(
                    fields
                        .iter()
                        .map(|(n, t)| (n.clone(), Some(t.clone())))
                        .collect(),
                ),
                Some(TypeKindInfo::Newtype { base, .. }) => {
                    Some(vec![("value".to_string(), Some(base.clone()))])
                }
                _ => None,
            };
        }
        if let Some(sig) = self.free_function_signature(callee) {
            return Some(sig.params.clone());
        }
        // Method / Type-function / Variant constructor
        if let Expr::Field {
            object,
            field,
            inferred_variant,
            ..
        } = callee
        {
            // Check Type.Variant or Type.type_fn
            let ty_opt = self
                .static_receiver_type(object, *inferred_variant)
                .or_else(|| self.infer_expr_type(object));
            if let Some(ty) = ty_opt
                && let Some(cid) = self.resolve_type_canonical(&ty)
            {
                if let Some(TypeKindInfo::One { variants }) = self.get_type_kind(&cid)
                    && let Some((_, vfields)) = variants.iter().find(|(vn, _)| vn == field)
                {
                    return Some(
                        vfields
                            .iter()
                            .map(|(n, t)| (n.clone(), Some(t.clone())))
                            .collect(),
                    );
                }
                if let Some(m) = self.visible_methods.get(&cid).and_then(|ms| ms.get(field)) {
                    return Some(
                        m.params
                            .iter()
                            .map(|(n, t, _)| (n.clone(), t.clone()))
                            .collect(),
                    );
                }
            }
        }
        None
    }

    /// Rewrites prefix-free `one` variants (`Rgb(255, 128, 0)` or `Black`) to qualified
    /// `Color.Rgb(255, 128, 0)` / `mod:Color.Black` whenever `expected_ty` is a known `one` type!
    fn rewrite_prefix_free_variant(&self, expr: &mut Expr, expected_ty: &TypeExpr) {
        let TypeExpr::Named { path, .. } = expected_ty else {
            return;
        };
        let Some(cid) = self.resolve_type_canonical(expected_ty) else {
            return;
        };
        let Some(TypeKindInfo::One { variants }) = self.get_type_kind(&cid) else {
            return;
        };

        let make_type_expr = |sp: Span| -> Expr {
            if path.len() == 2 {
                Expr::ModuleAccess {
                    module: path[0].clone(),
                    member: path[1].clone(),
                    span: sp,
                }
            } else {
                Expr::Ident(path[0].clone(), sp)
            }
        };

        match expr {
            Expr::Ident(vname, sp) => {
                if variants.iter().any(|(vn, vf)| vn == vname && vf.is_empty()) {
                    let s = *sp;
                    let field = vname.clone();
                    *expr = Expr::Field {
                        inferred_variant: true,
                        object: Box::new(make_type_expr(s)),
                        field,
                        span: s,
                    };
                }
            }
            Expr::Call { callee, .. } => {
                if let Expr::Ident(vname, sp) = callee.as_ref()
                    && variants.iter().any(|(vn, _)| vn == vname)
                {
                    let s = *sp;
                    let field = vname.clone();
                    **callee = Expr::Field {
                        inferred_variant: true,
                        object: Box::new(make_type_expr(s)),
                        field,
                        span: s,
                    };
                }
            }
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                for (_, body) in branches {
                    if let Some(Stmt::Expr { expr: tail, .. }) = body.last_mut() {
                        self.rewrite_prefix_free_variant(tail, expected_ty);
                    }
                }
                if let Some(Stmt::Expr { expr: tail, .. }) = else_body.last_mut() {
                    self.rewrite_prefix_free_variant(tail, expected_ty);
                }
            }
            _ => {}
        }
    }

    fn qualify_pattern(&self, pat: &mut Pattern, scrutinee_ty: Option<&TypeExpr>) {
        let Some(sc_ty) = scrutinee_ty else { return };
        let Pattern::Variant { path, bindings, .. } = pat else {
            return;
        };
        if let TypeExpr::Optional { inner, .. } = sc_ty {
            if path.len() == 1
                && path[0] == "Some"
                && let Some(first) = bindings.first_mut()
            {
                self.qualify_pattern(first, Some(inner));
            }
            return;
        }
        let TypeExpr::Named {
            path: ty_path,
            args,
            ..
        } = sc_ty
        else {
            return;
        };
        if ty_path.len() == 1 && ty_path[0] == "Result" {
            if path.len() == 1 && path[0] == "Ok" {
                if let (Some(first), Some(ok_ty)) = (bindings.first_mut(), args.first()) {
                    self.qualify_pattern(first, Some(ok_ty));
                }
            } else if path.len() == 1
                && path[0] == "Err"
                && let (Some(first), Some(err_ty)) = (bindings.first_mut(), args.get(1))
            {
                self.qualify_pattern(first, Some(err_ty));
            }
            return;
        }
        let Some(cid) = self.resolve_type_canonical(sc_ty) else {
            return;
        };
        let Some(TypeKindInfo::One { variants }) = self.get_type_kind(&cid) else {
            return;
        };

        if path.len() == 1
            && !matches!(path[0].as_str(), "Ok" | "Err" | "Some" | "None")
            && variants.iter().any(|(vn, _)| vn == &path[0])
        {
            let vname = path[0].clone();
            let mut full = ty_path.clone();
            full.push(vname);
            *path = full;
        }
        if let Some(vname) = path.last()
            && let Some((_, vfields)) = variants.iter().find(|(vn, _)| vn == vname)
        {
            for (bpat, (_, fty)) in bindings.iter_mut().zip(vfields.iter()) {
                self.qualify_pattern(bpat, Some(fty));
            }
        }
    }

    fn bind_pattern_vars(
        &mut self,
        pat: &Pattern,
        scrutinee_ty: Option<&TypeExpr>,
        shorthand: bool,
    ) {
        // Every syntactic binder shadows an outer function or width even
        // when a variant's field type cannot be recovered here.
        let mut names = HashSet::new();
        crate::concurrency_check::pattern_names(pat, &mut names);
        if let Some(scope) = self.declared_shift_widths.last_mut() {
            scope.extend(
                names
                    .into_iter()
                    .map(|name| (name, DeclaredShiftBinding::default())),
            );
        }
        let Some(sc_ty) = scrutinee_ty else { return };
        match pat {
            Pattern::Ident(n, _) => {
                let bound_ty = match sc_ty {
                    TypeExpr::Optional { inner, .. }
                        if shorthand && !matches!(inner.as_ref(), TypeExpr::Optional { .. }) =>
                    {
                        (**inner).clone()
                    }
                    other => other.clone(),
                };
                self.bind_var(n, Some(bound_ty));
            }
            Pattern::Variant { path, bindings, .. } => {
                if let TypeExpr::Optional { inner, .. } = sc_ty {
                    if path.len() == 1
                        && path[0] == "Some"
                        && let Some(first) = bindings.first()
                    {
                        self.bind_pattern_vars(first, Some(inner), false);
                    }
                    return;
                }
                if let TypeExpr::Named { path: tp, args, .. } = sc_ty
                    && tp.len() == 1
                    && tp[0] == "Result"
                {
                    let inner_ty = if path.len() == 1 && path[0] == "Ok" {
                        args.first()
                    } else if path.len() == 1 && path[0] == "Err" {
                        args.get(1)
                    } else {
                        None
                    };
                    if let (Some(first), Some(ty)) = (bindings.first(), inner_ty) {
                        self.bind_pattern_vars(first, Some(ty), false);
                    }
                    return;
                }
                if let Some(cid) = self.resolve_type_canonical(sc_ty)
                    && let Some(TypeKindInfo::One { variants }) = self.get_type_kind(&cid)
                    && let Some(vname) = path.last()
                    && let Some((_, vfields)) = variants.iter().find(|(vn, _)| vn == vname)
                {
                    for (bpat, (_, fty)) in bindings.iter().zip(vfields.iter()) {
                        self.bind_pattern_vars(bpat, Some(fty), false);
                    }
                }
            }
            _ => {}
        }
    }
}

fn return_payload<'a, 'b>(
    value: &'a mut Expr,
    ret: &'b TypeExpr,
    file: &str,
) -> Result<(&'a mut Expr, &'b TypeExpr), PhosError> {
    let Some((ok, err)) = crate::errors_opt::is_result_type(ret) else {
        return Ok((value, ret));
    };
    let expected = if crate::errors_opt::is_explicit_err(value) {
        err
    } else if crate::errors_opt::is_explicit_ok(value) {
        ok
    } else {
        return Ok((value, ok));
    };
    let Expr::Call { args, span, .. } = value else {
        unreachable!()
    };
    let [arg] = args.as_mut_slice() else {
        return Err(PhosError::new(
            file,
            *span,
            "Ok und Err erwarten genau einen Wert.",
        ));
    };
    Ok((&mut arg.value, expected))
}

fn value_ident(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Ident(n, _) => Some(n.as_str()),
        Expr::Attach {
            expr: inner,
            kind: AttachKind::Copy | AttachKind::Read | AttachKind::Take,
            ..
        } => value_ident(inner),
        _ => None,
    }
}

fn callee_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident(n, _) => Some(n.clone()),
        Expr::ModuleAccess { module, member, .. } => Some(format!("{module}:{member}")),
        _ => None,
    }
}

fn always_terminates(stmts: &[Stmt]) -> bool {
    for s in stmts {
        match s {
            Stmt::Return { .. } => return true,
            Stmt::If {
                branches,
                else_body: Some(eb),
                ..
            } if branches.iter().all(|(_, b)| always_terminates(b)) && always_terminates(eb) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn negate_expr(expr: &Expr) -> Option<Expr> {
    let sp = expr.span();
    match expr {
        Expr::Unary {
            op: UnaryOp::Not,
            expr: inner,
            ..
        } => Some((**inner).clone()),
        Expr::Binary {
            op: BinaryOp::Or,
            left,
            right,
            ..
        } => Some(Expr::Binary {
            op: BinaryOp::And,
            left: Box::new(negate_expr(left)?),
            right: Box::new(negate_expr(right)?),
            span: sp,
        }),
        Expr::Binary {
            op: BinaryOp::And,
            left,
            right,
            ..
        } => Some(Expr::Binary {
            op: BinaryOp::Or,
            left: Box::new(negate_expr(left)?),
            right: Box::new(negate_expr(right)?),
            span: sp,
        }),
        Expr::Binary {
            op, left, right, ..
        } => {
            let inv = match op {
                BinaryOp::Lt => BinaryOp::Ge,
                BinaryOp::Le => BinaryOp::Gt,
                BinaryOp::Gt => BinaryOp::Le,
                BinaryOp::Ge => BinaryOp::Lt,
                BinaryOp::Eq => BinaryOp::Ne,
                BinaryOp::Ne => BinaryOp::Eq,
                BinaryOp::In => BinaryOp::NotIn,
                BinaryOp::NotIn => BinaryOp::In,
                _ => return None,
            };
            Some(Expr::Binary {
                op: inv,
                left: left.clone(),
                right: right.clone(),
                span: sp,
            })
        }
        _ => None,
    }
}

fn flip_cmp(op: BinaryOp) -> BinaryOp {
    match op {
        BinaryOp::Lt => BinaryOp::Gt,
        BinaryOp::Le => BinaryOp::Ge,
        BinaryOp::Gt => BinaryOp::Lt,
        BinaryOp::Ge => BinaryOp::Le,
        other => other,
    }
}

fn add_var_cmp_const_fact(var: &str, op: BinaryOp, cv: &ConstVal, facts: &mut FactEnv) {
    match cv {
        ConstVal::Int(n) => match op {
            BinaryOp::Ge => facts.facts.push(Fact::IntGe(var.to_string(), *n)),
            BinaryOp::Gt => facts
                .facts
                .push(Fact::IntGe(var.to_string(), n.saturating_add(1))),
            BinaryOp::Le => facts.facts.push(Fact::IntLe(var.to_string(), *n)),
            BinaryOp::Lt => facts
                .facts
                .push(Fact::IntLe(var.to_string(), n.saturating_sub(1))),
            BinaryOp::Eq => facts.facts.push(Fact::IntEq(var.to_string(), *n)),
            _ => {}
        },
        ConstVal::Float(f) => match op {
            BinaryOp::Ge => facts.facts.push(Fact::FloatGe(var.to_string(), *f)),
            BinaryOp::Gt => facts.facts.push(Fact::FloatGt(var.to_string(), *f)),
            BinaryOp::Le => facts.facts.push(Fact::FloatLe(var.to_string(), *f)),
            BinaryOp::Lt => facts.facts.push(Fact::FloatLt(var.to_string(), *f)),
            BinaryOp::Eq => facts.facts.push(Fact::FloatEq(var.to_string(), *f)),
            _ => {}
        },
        _ => {}
    }
}

fn proves_var_cmp_const(var: &str, op: BinaryOp, cv: &ConstVal, facts: &FactEnv) -> bool {
    match cv {
        ConstVal::Int(n) => match op {
            BinaryOp::Ge => facts.int_min(var).is_some_and(|lo| lo >= *n),
            BinaryOp::Gt => facts.int_min(var).is_some_and(|lo| lo > *n),
            BinaryOp::Le => facts.int_max(var).is_some_and(|hi| hi <= *n),
            BinaryOp::Lt => facts.int_max(var).is_some_and(|hi| hi < *n),
            BinaryOp::Eq => facts.int_min(var) == Some(*n) && facts.int_max(var) == Some(*n),
            _ => false,
        },
        ConstVal::Float(f) => match op {
            BinaryOp::Ge => facts.proves_float_ge(var, *f, false),
            BinaryOp::Gt => facts.proves_float_ge(var, *f, true),
            BinaryOp::Le => facts.proves_float_le(var, *f, false),
            BinaryOp::Lt => facts.proves_float_le(var, *f, true),
            BinaryOp::Eq => {
                facts.proves_float_ge(var, *f, false) && facts.proves_float_le(var, *f, false)
            }
            _ => false,
        },
        _ => false,
    }
}

fn proves_var_cmp_var(a: &str, op: BinaryOp, b: &str, facts: &FactEnv) -> bool {
    if a == b {
        return matches!(op, BinaryOp::Le | BinaryOp::Ge | BinaryOp::Eq);
    }
    // Check via numeric bounds first
    if let (Some(a_max), Some(b_min)) = (facts.int_max(a), facts.int_min(b)) {
        match op {
            BinaryOp::Le if a_max <= b_min => return true,
            BinaryOp::Lt if a_max < b_min => return true,
            _ => {}
        }
    }
    if let (Some(a_min), Some(b_max)) = (facts.int_min(a), facts.int_max(b)) {
        match op {
            BinaryOp::Ge if a_min >= b_max => return true,
            BinaryOp::Gt if a_min > b_max => return true,
            _ => {}
        }
    }
    for f in &facts.facts {
        let Fact::VarRel(fa, fop, fb) = f else {
            continue;
        };
        match op {
            BinaryOp::Le => {
                if fa == a && fb == b && matches!(fop, RelOp::Le | RelOp::Lt | RelOp::Eq) {
                    return true;
                }
                if fa == b && fb == a && *fop == RelOp::Eq {
                    return true;
                }
            }
            BinaryOp::Lt => {
                if fa == a && fb == b && *fop == RelOp::Lt {
                    return true;
                }
            }
            BinaryOp::Ge => {
                if fa == b && fb == a && matches!(fop, RelOp::Le | RelOp::Lt | RelOp::Eq) {
                    return true;
                }
                if fa == a && fb == b && *fop == RelOp::Eq {
                    return true;
                }
            }
            BinaryOp::Gt => {
                if fa == b && fb == a && *fop == RelOp::Lt {
                    return true;
                }
            }
            BinaryOp::Eq if *fop == RelOp::Eq && ((fa == a && fb == b) || (fa == b && fb == a)) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn eval_binary_const(op: BinaryOp, l: ConstVal, r: ConstVal) -> Option<ConstVal> {
    match (op, l, r) {
        (BinaryOp::Add, ConstVal::Int(a), ConstVal::Int(b)) => {
            Some(ConstVal::Int(a.checked_add(b)?))
        }
        (BinaryOp::Sub, ConstVal::Int(a), ConstVal::Int(b)) => {
            Some(ConstVal::Int(a.checked_sub(b)?))
        }
        (BinaryOp::Mul, ConstVal::Int(a), ConstVal::Int(b)) => {
            Some(ConstVal::Int(a.checked_mul(b)?))
        }
        (BinaryOp::Div, ConstVal::Int(a), ConstVal::Int(b)) if b != 0 => {
            Some(ConstVal::Float(a as f64 / b as f64))
        }
        (BinaryOp::FloorDiv, ConstVal::Int(a), ConstVal::Int(b)) => {
            Some(ConstVal::Int(a.checked_div(b)?))
        }
        (BinaryOp::BitAnd, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Int(a & b)),
        (BinaryOp::BitOr, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Int(a | b)),
        (BinaryOp::BitXor, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Int(a ^ b)),
        (BinaryOp::Shl, ConstVal::Int(a), ConstVal::Int(b)) => {
            Some(ConstVal::Int(a.checked_shl(b.try_into().ok()?)?))
        }
        (BinaryOp::Shr, ConstVal::Int(a), ConstVal::Int(b)) => {
            Some(ConstVal::Int(a.checked_shr(b.try_into().ok()?)?))
        }
        (BinaryOp::Rem, ConstVal::Int(a), ConstVal::Int(b)) => {
            Some(ConstVal::Int(a.checked_rem(b)?))
        }
        (BinaryOp::Eq, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Bool(a == b)),
        (BinaryOp::Ne, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Bool(a != b)),
        (BinaryOp::Lt, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Bool(a < b)),
        (BinaryOp::Le, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Bool(a <= b)),
        (BinaryOp::Gt, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Bool(a > b)),
        (BinaryOp::Ge, ConstVal::Int(a), ConstVal::Int(b)) => Some(ConstVal::Bool(a >= b)),

        (BinaryOp::Add, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Float(a + b)),
        (BinaryOp::Sub, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Float(a - b)),
        (BinaryOp::Mul, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Float(a * b)),
        (BinaryOp::Div, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Float(a / b)),
        (BinaryOp::Eq, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Bool(a == b)),
        (BinaryOp::Ne, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Bool(a != b)),
        (BinaryOp::Lt, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Bool(a < b)),
        (BinaryOp::Le, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Bool(a <= b)),
        (BinaryOp::Gt, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Bool(a > b)),
        (BinaryOp::Ge, ConstVal::Float(a), ConstVal::Float(b)) => Some(ConstVal::Bool(a >= b)),

        (BinaryOp::Add, ConstVal::Str(a), ConstVal::Str(b)) => Some(ConstVal::Str(a + &b)),
        (BinaryOp::Eq, ConstVal::Str(a), ConstVal::Str(b)) => Some(ConstVal::Bool(a == b)),
        (BinaryOp::Ne, ConstVal::Str(a), ConstVal::Str(b)) => Some(ConstVal::Bool(a != b)),

        (BinaryOp::And, ConstVal::Bool(a), ConstVal::Bool(b)) => Some(ConstVal::Bool(a && b)),
        (BinaryOp::Or, ConstVal::Bool(a), ConstVal::Bool(b)) => Some(ConstVal::Bool(a || b)),
        (BinaryOp::Eq, ConstVal::Bool(a), ConstVal::Bool(b)) => Some(ConstVal::Bool(a == b)),
        (BinaryOp::Ne, ConstVal::Bool(a), ConstVal::Bool(b)) => Some(ConstVal::Bool(a != b)),

        (BinaryOp::Add, ConstVal::Flags(c1, a), ConstVal::Flags(c2, b)) if c1 == c2 => {
            Some(ConstVal::Flags(c1, a | b))
        }
        (BinaryOp::Sub, ConstVal::Flags(c1, a), ConstVal::Flags(c2, b)) if c1 == c2 => {
            Some(ConstVal::Flags(c1, a & !b))
        }
        (BinaryOp::Eq, ConstVal::Flags(c1, a), ConstVal::Flags(c2, b)) if c1 == c2 => {
            Some(ConstVal::Bool(a == b))
        }
        (BinaryOp::Ne, ConstVal::Flags(c1, a), ConstVal::Flags(c2, b)) if c1 == c2 => {
            Some(ConstVal::Bool(a != b))
        }
        _ => None,
    }
}

fn substitute_expr(expr: &Expr, subst: &HashMap<String, Expr>) -> Expr {
    match expr {
        Expr::Ident(name, _) => subst.get(name).cloned().unwrap_or_else(|| expr.clone()),
        Expr::List(items, sp) => Expr::List(
            items.iter().map(|i| substitute_expr(i, subst)).collect(),
            *sp,
        ),
        Expr::Field {
            object,
            field,
            span,
            inferred_variant,
        } => Expr::Field {
            inferred_variant: *inferred_variant,
            object: Box::new(substitute_expr(object, subst)),
            field: field.clone(),
            span: *span,
        },
        Expr::Call { callee, args, span } => Expr::Call {
            callee: Box::new(substitute_expr(callee, subst)),
            args: args
                .iter()
                .map(|a| CallArg {
                    name: a.name.clone(),
                    value: substitute_expr(&a.value, subst),
                    span: a.span,
                })
                .collect(),
            span: *span,
        },
        Expr::Index {
            object,
            index,
            span,
        } => Expr::Index {
            object: Box::new(substitute_expr(object, subst)),
            index: Box::new(substitute_expr(index, subst)),
            span: *span,
        },
        Expr::Range {
            start,
            end,
            inclusive,
            span,
        } => Expr::Range {
            start: Box::new(substitute_expr(start, subst)),
            end: Box::new(substitute_expr(end, subst)),
            inclusive: *inclusive,
            span: *span,
        },
        Expr::Unary { op, expr, span } => Expr::Unary {
            op: *op,
            expr: Box::new(substitute_expr(expr, subst)),
            span: *span,
        },
        Expr::Binary {
            op,
            left,
            right,
            span,
        } => Expr::Binary {
            op: *op,
            left: Box::new(substitute_expr(left, subst)),
            right: Box::new(substitute_expr(right, subst)),
            span: *span,
        },
        Expr::Attach { expr, kind, span } => Expr::Attach {
            expr: Box::new(substitute_expr(expr, subst)),
            kind: *kind,
            span: *span,
        },
        _ => expr.clone(),
    }
}

fn format_type_expr(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Optional { inner, .. } => format!("{}?", format_type_expr(inner)),
        TypeExpr::FnType { params, ret, .. } => {
            let ps: Vec<String> = params.iter().map(format_type_expr).collect();
            match ret {
                Some(r) => format!("fn({}) -> {}", ps.join(", "), format_type_expr(r)),
                None => format!("fn({})", ps.join(", ")),
            }
        }
        TypeExpr::Named { path, args, .. } => {
            let base = path.join(":");
            if args.is_empty() {
                base
            } else {
                let a: Vec<String> = args.iter().map(format_type_expr).collect();
                format!("{base}[{}]", a.join(", "))
            }
        }
    }
}

fn format_expr(expr: &Expr) -> String {
    match expr {
        Expr::Int(v, _) => v.to_string(),
        Expr::Float(v, _) => format!("{v}"),
        Expr::Str(s, _) => format!("{s:?}"),
        Expr::Bool(b, _) => b.to_string(),
        Expr::Ident(n, _) => n.clone(),
        Expr::ModuleAccess { module, member, .. } => format!("{module}:{member}"),
        Expr::Field { object, field, .. } => format!("{}.{field}", format_expr(object)),
        Expr::Range {
            start,
            end,
            inclusive,
            ..
        } => {
            let op = if *inclusive { "..=" } else { ".." };
            format!("{}{op}{}", format_expr(start), format_expr(end))
        }
        Expr::Unary { op, expr, .. } => match op {
            UnaryOp::Neg => format!("-{}", format_expr(expr)),
            UnaryOp::Not => format!("not {}", format_expr(expr)),
        },
        Expr::Binary {
            op, left, right, ..
        } => {
            let op_s = match op {
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                BinaryOp::Div => "/",
                BinaryOp::FloorDiv => "//",
                BinaryOp::BitAnd => "&",
                BinaryOp::BitOr => "|",
                BinaryOp::BitXor => "^",
                BinaryOp::Shl => "<<",
                BinaryOp::Shr => ">>",
                BinaryOp::Rem => "%",
                BinaryOp::Eq => "==",
                BinaryOp::Ne => "!=",
                BinaryOp::Lt => "<",
                BinaryOp::Le => "<=",
                BinaryOp::Gt => ">",
                BinaryOp::Ge => ">=",
                BinaryOp::In => "in",
                BinaryOp::NotIn => "not in",
                BinaryOp::And => "and",
                BinaryOp::Or => "or",
            };
            format!("{} {op_s} {}", format_expr(left), format_expr(right))
        }
        Expr::Call { callee, args, .. } => {
            let a: Vec<String> = args.iter().map(|x| format_expr(&x.value)).collect();
            format!("{}({})", format_expr(callee), a.join(", "))
        }
        Expr::Attach { expr, kind, .. } => format!("{}!{kind:?}", format_expr(expr)),
        _ => "<expr>".to_string(),
    }
}

fn stmt_span(stmt: &Stmt) -> Span {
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

fn is_numeric_literal_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Int(_, _) | Expr::Float(_, _) => true,
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => matches!(expr.as_ref(), Expr::Int(_, _) | Expr::Float(_, _)),
        _ => false,
    }
}

fn normalize_builtin_type_name(name: &str) -> &str {
    match name {
        "int" | "Int" | "I64" => "Int",
        "float" | "Float" | "F64" => "Float",
        "str" | "Str" => "Str",
        "bool" | "Bool" => "Bool",
        "char" | "Char" => "Char",
        "list" | "List" => "List",
        "map" | "Map" => "Map",
        other => other,
    }
}

fn literal_fits_type(lit_ty: &TypeExpr, target_ty: &TypeExpr) -> bool {
    let (
        TypeExpr::Named { path: lp, .. },
        TypeExpr::Named {
            path: tp, args: ta, ..
        },
    ) = (lit_ty, target_ty)
    else {
        return false;
    };
    if lp.len() != 1 || tp.len() != 1 || !ta.is_empty() {
        return false;
    }
    let l = normalize_builtin_type_name(&lp[0]);
    let t = tp[0].as_str();
    match l {
        "Int" => matches!(
            t,
            "Int"
                | "int"
                | "I8"
                | "I16"
                | "I32"
                | "I64"
                | "I128"
                | "U8"
                | "U16"
                | "U32"
                | "U64"
                | "U128"
                | "Usize"
                | "Float"
                | "float"
                | "F32"
                | "F64"
        ),
        "Float" => matches!(t, "Float" | "float" | "F32" | "F64"),
        _ => false,
    }
}

fn describe_if_branch_type(bty: &IfBranchType) -> String {
    match bty {
        IfBranchType::Concrete(ty, _) => format_type_expr(ty),
        IfBranchType::NoneLit(_) => "None".to_string(),
        IfBranchType::Void(_) => "None".to_string(),
        IfBranchType::Diverges => "!".to_string(),
        IfBranchType::Unknown => "?".to_string(),
    }
}
