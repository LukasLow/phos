//! Recursive copyability analysis for resources with `__before_free__`.
//!
//! A type that defines `__before_free__` is never copyable. Any type owning a
//! non-copyable component — through struct fields, enum variants, `from` error
//! variants, Optionals, `Result`, containers, newtypes, or concrete generic
//! instantiations — is also non-copyable. If copyability cannot be proven,
//! copying is rejected with a diagnostic path to the offending component.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::codegen::ModuleApi;
use crate::types_check::is_builtin_copy_type_name;

/// Sentinel name used internally when one side of a partially inferred
/// `Result` (e.g. unannotated `Ok(x)` or `Err(e)`) is unknown.
pub const UNKNOWN_TYPE_SENTINEL: &str = "__phos_unknown_type__";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NonCopyCause {
    /// Type directly defines `__before_free__`.
    HasBeforeFree(String),
    /// Generic type parameter without a `Clone` bound.
    UnboundedGeneric(String),
    /// Copyability of this type or component cannot be proven.
    Unprovable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonCopyError {
    /// Ordered path segments from the copied outer type to the offending part.
    pub path: Vec<String>,
    pub cause: NonCopyCause,
}

impl NonCopyError {
    pub fn render_path(&self) -> String {
        self.path.join(" -> ")
    }

    pub fn cause_text(&self) -> String {
        match &self.cause {
            NonCopyCause::HasBeforeFree(ty) => format!("`{ty}` definiert `__before_free__`"),
            NonCopyCause::UnboundedGeneric(name) => {
                format!("generischer Typparameter `{name}` hat keinen `Clone`-Nachweis")
            }
            NonCopyCause::Unprovable(desc) => {
                format!("Kopierbarkeit von `{desc}` konnte nicht nachgewiesen werden")
            }
        }
    }

    pub fn hint(&self) -> String {
        match &self.cause {
            NonCopyCause::HasBeforeFree(_) => {
                "Nutze `!take` für einen Besitzwechsel oder eine explizite Methode wie `duplicate(self)` (bei Bedarf mit `Result`).".to_string()
            }
            NonCopyCause::UnboundedGeneric(name) => {
                format!(
                    "Ergänze eine `Clone`-Schranke (z. B. `[{name} Clone]`) oder übergib den Wert per `!take`."
                )
            }
            NonCopyCause::Unprovable(_) => {
                "Gib einen konkreten, kopierbaren Typ an (z. B. per Typannotation) oder nutze `!take` statt einer Kopie.".to_string()
            }
        }
    }

    fn prepend_segment(mut self, segment: String) -> Self {
        if self.path.first().map(String::as_str) != Some(segment.as_str()) {
            self.path.insert(0, segment);
        }
        self
    }

    fn prepend_segments(mut self, prefix: &[String]) -> Self {
        let mut combined = Vec::with_capacity(prefix.len() + self.path.len());
        combined.extend(prefix.iter().cloned());
        for seg in self.path {
            if combined.last().map(String::as_str) != Some(seg.as_str()) {
                combined.push(seg);
            }
        }
        self.path = combined;
        self
    }

    fn outranks(&self, other: &Self) -> bool {
        self.priority() > other.priority()
            || (self.priority() == other.priority() && self.path.len() < other.path.len())
    }

    /// Higher priority means a more concrete reason (prefer `__before_free__` over unknown).
    fn priority(&self) -> u8 {
        match self.cause {
            NonCopyCause::HasBeforeFree(_) => 3,
            NonCopyCause::UnboundedGeneric(_) => 2,
            NonCopyCause::Unprovable(_) => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamDep {
    pub param_index: usize,
    pub param_name: String,
    pub path: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeCopySummary {
    /// Unconditionally non-copyable regardless of generic arguments.
    NonCopy(NonCopyError, Vec<ParamDep>),
    /// Copyable iff every referenced generic parameter is copyable.
    /// Empty `param_deps` means unconditionally copyable.
    Conditional {
        param_count: usize,
        param_deps: Vec<ParamDep>,
    },
}

impl TypeCopySummary {
    // Use the same error and parameter paths inside enclosing definitions
    // and at explicit copy sites.
    fn instantiate(&self, rendered: &str, arity: usize) -> (Option<NonCopyError>, &[ParamDep]) {
        match self {
            Self::NonCopy(err, _) if arity == 0 => (Some(err.clone()), &[]),
            Self::NonCopy(err, deps) => (Some(rewrite_root_with_args(err.clone(), rendered)), deps),
            Self::Conditional {
                param_count,
                param_deps,
            } if !param_deps.is_empty() && arity < *param_count => (
                Some(NonCopyError {
                    path: vec![rendered.to_owned()],
                    cause: NonCopyCause::Unprovable(rendered.to_owned()),
                }),
                &[],
            ),
            Self::Conditional { param_deps, .. } => (None, param_deps),
        }
    }
}

/// Split a parsed generic entry like `"Item: Printable & Clone"` into `("Item", ["Printable", "Clone"])`.
pub fn split_generic_param(raw: &str) -> (&str, Vec<&str>) {
    match raw.split_once(": ") {
        Some((name, bounds)) => (
            name.trim(),
            bounds
                .split(" & ")
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .collect(),
        ),
        None => (raw.trim(), Vec::new()),
    }
}

pub fn generic_has_clone_bound(raw: &str) -> bool {
    split_generic_param(raw).1.contains(&"Clone")
}

/// Collect all locally declared types that define `__before_free__`.
pub fn collect_drop_types(program: &Program) -> HashSet<String> {
    let mut drops = HashSet::new();
    for item in &program.items {
        if let Item::Fn(f) = item
            && f.name == "__before_free__"
            && let Some(recv) = &f.receiver
            && recv.len() == 1
        {
            drops.insert(recv[0].clone());
        }
    }
    drops
}

/// Format a `TypeExpr` in Phos syntax for diagnostics.
pub fn format_type(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Optional { inner, .. } => format!("{}?", format_type(inner)),
        TypeExpr::FnType { params, ret, .. } => {
            let ps: Vec<String> = params.iter().map(format_type).collect();
            match ret {
                Some(r) => format!("fn({}) -> {}", ps.join(", "), format_type(r)),
                None => format!("fn({})", ps.join(", ")),
            }
        }
        TypeExpr::Named { path, args, .. } => {
            let base = if path.len() == 1 && path[0] == UNKNOWN_TYPE_SENTINEL {
                "_".to_string()
            } else {
                path.join(":")
            };
            if args.is_empty() {
                base
            } else {
                let rendered: Vec<String> = args.iter().map(format_type).collect();
                format!("{base}[{}]", rendered.join(", "))
            }
        }
    }
}

/// Format a user-facing Phos diagnostic `(message, hint)` for a forbidden copy.
pub fn format_copy_diagnostic(
    context: &str,
    ty: Option<&TypeExpr>,
    err: Option<&NonCopyError>,
) -> (String, String) {
    let Some(err) = err else {
        return (
            format!(
                "{context}: Kopierbarkeit konnte nicht nachgewiesen werden (Typ ist unbekannt)."
            ),
            "Gib einen konkreten, kopierbaren Typ an (z. B. per Typannotation) oder nutze `!take` statt einer Kopie.".to_string(),
        );
    };
    let ty_label = ty.map(format_type);
    let path = err.render_path();
    let cause = err.cause_text();
    let msg = match ty_label {
        Some(t) if path == t => format!("{context}: Typ `{t}` ist nicht kopierbar ({cause})."),
        Some(t) => format!("{context}: Typ `{t}` ist nicht kopierbar: Pfad `{path}` ({cause})."),
        None => format!("{context}: Wert ist nicht kopierbar: Pfad `{path}` ({cause})."),
    };
    (msg, err.hint())
}

/// Build compositional copyability summaries for all types visible in `program`
/// (local definitions plus symbols imported via `from ... import`).
pub fn build_module_summaries(
    program: &Program,
    external_apis: &HashMap<String, ModuleApi>,
) -> HashMap<String, TypeCopySummary> {
    let drop_types = collect_drop_types(program);
    let mut summaries: HashMap<String, TypeCopySummary> = HashMap::new();

    // Seed with imported symbols from `from ... import`.
    for imp in &program.from_imports {
        let mod_name = program.symbol_module(imp);
        if let Some(dep) = external_apis.get(mod_name) {
            for sym in &imp.symbols {
                if let Some(summary) = dep.copy_summaries.get(&sym.name) {
                    summaries.insert(sym.local_name().to_string(), summary.clone());
                }
            }
        }
    }

    // Initialize every local type definition optimistically (except direct drop types).
    for item in &program.items {
        match item {
            Item::TypeAll(s) => {
                let initial = if drop_types.contains(&s.name) {
                    direct_drop_summary(&s.name)
                } else {
                    TypeCopySummary::Conditional {
                        param_count: s.generics.len(),
                        param_deps: Vec::new(),
                    }
                };
                summaries.insert(s.name.clone(), initial);
            }
            Item::TypeOne(e) => {
                let initial = if drop_types.contains(&e.name) {
                    direct_drop_summary(&e.name)
                } else {
                    TypeCopySummary::Conditional {
                        param_count: e.generics.len(),
                        param_deps: Vec::new(),
                    }
                };
                summaries.insert(e.name.clone(), initial);
            }
            Item::TypeNewtype(n) => {
                let initial = if drop_types.contains(&n.name) {
                    direct_drop_summary(&n.name)
                } else {
                    TypeCopySummary::Conditional {
                        param_count: 0,
                        param_deps: Vec::new(),
                    }
                };
                summaries.insert(n.name.clone(), initial);
            }
            Item::TypeAny(a) => {
                let initial = if drop_types.contains(&a.name) {
                    direct_drop_summary(&a.name)
                } else {
                    TypeCopySummary::Conditional {
                        param_count: 0,
                        param_deps: Vec::new(),
                    }
                };
                summaries.insert(a.name.clone(), initial);
            }
            Item::Unit(u) => {
                let initial = if drop_types.contains(&u.name) {
                    direct_drop_summary(&u.name)
                } else {
                    TypeCopySummary::Conditional {
                        param_count: 0,
                        param_deps: Vec::new(),
                    }
                };
                summaries.insert(u.name.clone(), initial);
            }
            Item::Alias(name, _) => {
                summaries.insert(
                    name.clone(),
                    TypeCopySummary::Conditional {
                        param_count: 0,
                        param_deps: Vec::new(),
                    },
                );
            }
            Item::Const(_) | Item::Fn(_) => {}
        }
    }

    // Fixed-point propagation over local types so direct & mutual recursion
    // (including generic types with permuted parameters) converges deterministically.
    loop {
        let mut changed = false;
        for item in &program.items {
            let Some((type_name, mut next_summary)) =
                compute_item_summary(item, &drop_types, &summaries, external_apis)
            else {
                continue;
            };
            let previous = summaries.get(&type_name);
            // Keep the strongest unconditional failure independently of
            // parameter paths. Recursive edges may rediscover longer proofs.
            let deps = match &mut next_summary {
                TypeCopySummary::NonCopy(err, deps) => {
                    if let Some(TypeCopySummary::NonCopy(old, _)) = previous
                        && !err.outranks(old)
                    {
                        *err = old.clone();
                    }
                    deps
                }
                TypeCopySummary::Conditional { param_deps, .. } => {
                    if matches!(previous, Some(TypeCopySummary::NonCopy(..))) {
                        continue;
                    }
                    param_deps
                }
            };
            // Swapped generic arguments can change discovery order on every pass.
            deps.sort_unstable_by_key(|dep| dep.param_index);
            if previous != Some(&next_summary) {
                summaries.insert(type_name, next_summary);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    summaries
}

fn direct_drop_summary(name: &str) -> TypeCopySummary {
    TypeCopySummary::NonCopy(
        NonCopyError {
            path: vec![name.to_string()],
            cause: NonCopyCause::HasBeforeFree(name.to_string()),
        },
        Vec::new(),
    )
}

// A concrete parameter can provide a shorter diagnostic even when another
// field already makes the entire type non-copyable.
#[derive(Default)]
struct EvalOutcome {
    error: Option<NonCopyError>,
    deps: Vec<ParamDep>,
}

impl EvalOutcome {
    fn unprovable(name: String) -> Self {
        Self {
            error: Some(NonCopyError {
                path: vec![name.clone()],
                cause: NonCopyCause::Unprovable(name),
            }),
            deps: Vec::new(),
        }
    }

    fn include(&mut self, field: Self, segment: String) {
        merge_param_deps(&mut self.deps, field.deps, &segment);
        if let Some(err) = field.error {
            keep_stronger_error(&mut self.error, err.prepend_segment(segment));
        }
    }

    fn summary(self, param_count: usize) -> TypeCopySummary {
        match self.error {
            Some(err) => TypeCopySummary::NonCopy(err, self.deps),
            None => TypeCopySummary::Conditional {
                param_count,
                param_deps: self.deps,
            },
        }
    }
}

fn compute_item_summary(
    item: &Item,
    drop_types: &HashSet<String>,
    local_summaries: &HashMap<String, TypeCopySummary>,
    external_apis: &HashMap<String, ModuleApi>,
) -> Option<(String, TypeCopySummary)> {
    match item {
        Item::TypeAll(s) => {
            if drop_types.contains(&s.name) {
                return Some((s.name.clone(), direct_drop_summary(&s.name)));
            }
            let generic_names: Vec<String> = s
                .generics
                .iter()
                .map(|g| split_generic_param(g).0.to_string())
                .collect();
            let mut outcome = EvalOutcome::default();
            for f in &s.fields {
                let seg = format!("{}.{}", s.name, f.name);
                outcome.include(
                    eval_type_in_def(&f.ty, &generic_names, local_summaries, external_apis),
                    seg,
                );
            }
            let summary = outcome.summary(generic_names.len());
            Some((s.name.clone(), summary))
        }
        Item::TypeOne(e) => {
            if drop_types.contains(&e.name) {
                return Some((e.name.clone(), direct_drop_summary(&e.name)));
            }
            let generic_names: Vec<String> = e
                .generics
                .iter()
                .map(|g| split_generic_param(g).0.to_string())
                .collect();
            let mut outcome = EvalOutcome::default();
            for v in &e.variants {
                for (idx, f) in v.fields.iter().enumerate() {
                    let seg = if f.name.is_empty() || f.name.starts_with('_') {
                        format!("{}.{}[{idx}]", e.name, v.name)
                    } else {
                        format!("{}.{}.{}", e.name, v.name, f.name)
                    };
                    outcome.include(
                        eval_type_in_def(&f.ty, &generic_names, local_summaries, external_apis),
                        seg,
                    );
                }
            }
            for fe in &e.from_errors {
                let seg = format!("{}.from({})", e.name, format_type(&fe.ty));
                outcome.include(
                    eval_type_in_def(&fe.ty, &generic_names, local_summaries, external_apis),
                    seg,
                );
            }
            let summary = outcome.summary(generic_names.len());
            Some((e.name.clone(), summary))
        }
        Item::TypeNewtype(n) => {
            if drop_types.contains(&n.name) {
                return Some((n.name.clone(), direct_drop_summary(&n.name)));
            }
            let seg = format!("{}.value", n.name);
            let mut outcome = EvalOutcome::default();
            outcome.include(
                eval_type_in_def(&n.base, &[], local_summaries, external_apis),
                seg,
            );
            let summary = outcome.summary(0);
            Some((n.name.clone(), summary))
        }
        Item::TypeAny(a) => {
            let summary = if drop_types.contains(&a.name) {
                direct_drop_summary(&a.name)
            } else {
                TypeCopySummary::Conditional {
                    param_count: 0,
                    param_deps: Vec::new(),
                }
            };
            Some((a.name.clone(), summary))
        }
        Item::Unit(u) => {
            let summary = if drop_types.contains(&u.name) {
                direct_drop_summary(&u.name)
            } else {
                TypeCopySummary::Conditional {
                    param_count: 0,
                    param_deps: Vec::new(),
                }
            };
            Some((u.name.clone(), summary))
        }
        Item::Alias(name, ty) => {
            let mut outcome = EvalOutcome::default();
            outcome.include(
                eval_type_in_def(ty, &[], local_summaries, external_apis),
                name.clone(),
            );
            let summary = outcome.summary(0);
            Some((name.clone(), summary))
        }
        Item::Const(_) | Item::Fn(_) => None,
    }
}

fn keep_stronger_error(slot: &mut Option<NonCopyError>, candidate: NonCopyError) {
    match slot {
        None => *slot = Some(candidate),
        Some(existing) if candidate.outranks(existing) => *slot = Some(candidate),
        _ => {}
    }
}

fn merge_param_deps(target: &mut Vec<ParamDep>, incoming: Vec<ParamDep>, prefix_seg: &str) {
    for mut dep in incoming {
        if dep.path.first().map(String::as_str) != Some(prefix_seg) {
            dep.path.insert(0, prefix_seg.to_string());
        }
        if let Some(existing) = target.iter_mut().find(|d| d.param_index == dep.param_index) {
            if dep.path.len() < existing.path.len() {
                *existing = dep;
            }
        } else {
            target.push(dep);
        }
    }
}

fn merge_param_deps_prefix(target: &mut Vec<ParamDep>, incoming: Vec<ParamDep>, prefix: &[String]) {
    for dep in incoming {
        let mut path = Vec::with_capacity(prefix.len() + dep.path.len());
        path.extend(prefix.iter().cloned());
        for seg in dep.path {
            if path.last().map(String::as_str) != Some(seg.as_str()) {
                path.push(seg);
            }
        }
        let next = ParamDep {
            param_index: dep.param_index,
            param_name: dep.param_name,
            path,
        };
        if let Some(existing) = target
            .iter_mut()
            .find(|d| d.param_index == next.param_index)
        {
            if next.path.len() < existing.path.len() {
                *existing = next;
            }
        } else {
            target.push(next);
        }
    }
}

// Keep the proof tied to the exact Rust type emitted by codegen.
pub(crate) fn is_std_vec_deque(path: &[String]) -> bool {
    path == ["std", "collections", "VecDeque"]
}

/// Each suffix names one required type argument in the diagnostic path.
/// Both definition summaries and use-site checks must visit all of them.
fn container_components(path: &[String]) -> Option<&'static [&'static str]> {
    match path {
        [name] => match name.as_str() {
            "List" | "list" => Some(&["[Element]"]),
            "Option" => Some(&[""]),
            "Map" | "map" => Some(&[".Key", ".Value"]),
            "Result" => Some(&[".Ok", ".Err"]),
            _ => None,
        },
        _ if is_std_vec_deque(path) => Some(&["[Element]"]),
        _ => None,
    }
}

fn eval_type_in_def(
    ty: &TypeExpr,
    generic_names: &[String],
    local_summaries: &HashMap<String, TypeCopySummary>,
    external_apis: &HashMap<String, ModuleApi>,
) -> EvalOutcome {
    match ty {
        TypeExpr::FnType { .. } => EvalOutcome::default(),
        TypeExpr::Optional { inner, .. } => {
            let mut outcome = EvalOutcome::default();
            outcome.include(
                eval_type_in_def(inner, generic_names, local_summaries, external_apis),
                format_type(ty),
            );
            outcome
        }
        TypeExpr::Named { path, args, .. } => {
            if path.len() == 1 {
                let name = path[0].as_str();
                if name == UNKNOWN_TYPE_SENTINEL {
                    return EvalOutcome::unprovable("_".to_string());
                }
                if args.is_empty() && is_always_copyable_builtin(name) {
                    return EvalOutcome::default();
                }
                if args.is_empty()
                    && let Some(param_index) = generic_names.iter().position(|g| g == name)
                {
                    return EvalOutcome {
                        error: None,
                        deps: vec![ParamDep {
                            param_index,
                            param_name: name.to_string(),
                            path: Vec::new(),
                        }],
                    };
                }
            }
            if let Some(components) = container_components(path) {
                let rendered = format_type(ty);
                if args.len() != components.len() {
                    return EvalOutcome::unprovable(rendered);
                }
                let mut outcome = EvalOutcome::default();
                for (arg, suffix) in args.iter().zip(components) {
                    outcome.include(
                        eval_type_in_def(arg, generic_names, local_summaries, external_apis),
                        format!("{rendered}{suffix}"),
                    );
                }
                return outcome;
            }
            let Some(summary) = lookup_summary(path, local_summaries, external_apis) else {
                return EvalOutcome::unprovable(format_type(ty));
            };
            apply_summary_in_def(
                ty,
                args,
                summary,
                generic_names,
                local_summaries,
                external_apis,
            )
        }
    }
}

fn apply_summary_in_def(
    whole_ty: &TypeExpr,
    args: &[TypeExpr],
    summary: &TypeCopySummary,
    generic_names: &[String],
    local_summaries: &HashMap<String, TypeCopySummary>,
    external_apis: &HashMap<String, ModuleApi>,
) -> EvalOutcome {
    let rendered = format_type(whole_ty);
    let (error, deps) = summary.instantiate(&rendered, args.len());
    let mut outcome = EvalOutcome {
        error,
        deps: Vec::new(),
    };
    for dep in deps {
        let Some(arg_ty) = args.get(dep.param_index) else {
            // Missing arguments for a conditional summary were rejected above.
            continue;
        };
        let prefix = rewrite_dep_prefix(&dep.path, &rendered, !args.is_empty());
        let inner = eval_type_in_def(arg_ty, generic_names, local_summaries, external_apis);
        if let Some(err) = inner.error {
            keep_stronger_error(&mut outcome.error, err.prepend_segments(&prefix));
        }
        merge_param_deps_prefix(&mut outcome.deps, inner.deps, &prefix);
    }
    outcome
}

/// Check whether `ty` is provably copyable in a function/method context.
///
/// `active_generics` maps every in-scope generic type parameter name to whether
/// it carries a `Clone` proof (`true`) or not (`false`).
pub fn check_type_copyable(
    ty: &TypeExpr,
    own_api: &ModuleApi,
    external_apis: &HashMap<String, ModuleApi>,
    active_generics: &HashMap<String, bool>,
) -> Result<(), NonCopyError> {
    match ty {
        TypeExpr::FnType { .. } => Ok(()),
        TypeExpr::Optional { inner, .. } => {
            let seg = format_type(ty);
            check_type_copyable(inner, own_api, external_apis, active_generics)
                .map_err(|err| err.prepend_segment(seg))
        }
        TypeExpr::Named { path, args, .. } => {
            let rendered = format_type(ty);
            if path.len() == 1 {
                let name = path[0].as_str();
                if name == UNKNOWN_TYPE_SENTINEL {
                    return Err(NonCopyError {
                        path: vec!["_".to_string()],
                        cause: NonCopyCause::Unprovable("_".to_string()),
                    });
                }
                if args.is_empty() && is_always_copyable_builtin(name) {
                    return Ok(());
                }
                if args.is_empty()
                    && let Some(&has_clone) = active_generics.get(name)
                {
                    return if has_clone {
                        Ok(())
                    } else {
                        Err(NonCopyError {
                            path: vec![name.to_string()],
                            cause: NonCopyCause::UnboundedGeneric(name.to_string()),
                        })
                    };
                }
            }
            if let Some(components) = container_components(path) {
                if args.len() != components.len() {
                    return Err(NonCopyError {
                        path: vec![rendered.clone()],
                        cause: NonCopyCause::Unprovable(rendered),
                    });
                }
                let mut best_err = None;
                for (arg, suffix) in args.iter().zip(components) {
                    if let Err(err) =
                        check_type_copyable(arg, own_api, external_apis, active_generics)
                    {
                        keep_stronger_error(
                            &mut best_err,
                            err.prepend_segment(format!("{rendered}{suffix}")),
                        );
                    }
                }
                return best_err.map_or(Ok(()), Err);
            }

            let Some(summary) = lookup_summary(path, &own_api.copy_summaries, external_apis) else {
                return Err(NonCopyError {
                    path: vec![rendered.clone()],
                    cause: NonCopyCause::Unprovable(rendered),
                });
            };
            let (mut best_err, deps) = summary.instantiate(&rendered, args.len());
            for dep in deps {
                let prefix = rewrite_dep_prefix(&dep.path, &rendered, !args.is_empty());
                let Some(arg_ty) = args.get(dep.param_index) else {
                    keep_stronger_error(
                        &mut best_err,
                        NonCopyError {
                            path: prefix,
                            cause: NonCopyCause::Unprovable(rendered.clone()),
                        },
                    );
                    continue;
                };
                if let Err(err) =
                    check_type_copyable(arg_ty, own_api, external_apis, active_generics)
                {
                    keep_stronger_error(&mut best_err, err.prepend_segments(&prefix));
                }
            }
            best_err.map_or(Ok(()), Err)
        }
    }
}

fn is_always_copyable_builtin(name: &str) -> bool {
    is_builtin_copy_type_name(name)
        || WideNumberKind::from_name(name).is_some()
        || matches!(name, "Str" | "str" | "AnyErr")
}

/// Qualify unqualified type names defined in `module` so types returned from
/// external function/field/variant signatures resolve cleanly in the caller.
pub fn qualify_external_type(ty: &TypeExpr, module: &str, api: &ModuleApi) -> TypeExpr {
    qualify_scoped_type(ty, module, api, &[])
}

/// Resolve names in the declaring module, leaving bound parameters for
/// substitution with the caller's (possibly local) type arguments.
pub(crate) fn qualify_scoped_type(
    ty: &TypeExpr,
    module: &str,
    api: &ModuleApi,
    generics: &[String],
) -> TypeExpr {
    match ty {
        TypeExpr::Optional { inner, span } => TypeExpr::Optional {
            inner: Box::new(qualify_scoped_type(inner, module, api, generics)),
            span: *span,
        },
        TypeExpr::FnType { params, ret, span } => TypeExpr::FnType {
            params: params
                .iter()
                .map(|p| qualify_scoped_type(p, module, api, generics))
                .collect(),
            ret: ret
                .as_ref()
                .map(|r| Box::new(qualify_scoped_type(r, module, api, generics))),
            span: *span,
        },
        TypeExpr::Named { path, args, span } => {
            let qualified_args = args
                .iter()
                .map(|a| qualify_scoped_type(a, module, api, generics))
                .collect();
            let qualified_path = if path.len() == 1
                && !is_always_copyable_builtin(&path[0])
                && container_components(path).is_none()
                && !generics.iter().any(|g| split_generic_param(g).0 == path[0])
            {
                if let Some((route, name)) = api.private_types.get(&path[0]) {
                    vec![format!("{module}:{route}"), name.clone()]
                } else if api.copy_summaries.contains_key(&path[0]) {
                    vec![module.to_string(), path[0].clone()]
                } else {
                    path.clone()
                }
            } else if let [route, name] = path.as_slice()
                && api.dependency_summary(route, name).is_some()
            {
                // A re-export crosses another module boundary. Keep the
                // route in the module slot, distinct from Rust type paths.
                vec![format!("{module}:{route}"), name.clone()]
            } else {
                path.clone()
            };
            TypeExpr::Named {
                path: qualified_path,
                args: qualified_args,
                span: *span,
            }
        }
    }
}

fn lookup_summary<'a>(
    path: &[String],
    local_summaries: &'a HashMap<String, TypeCopySummary>,
    external_apis: &'a HashMap<String, ModuleApi>,
) -> Option<&'a TypeCopySummary> {
    match path {
        [name] => local_summaries.get(name),
        [module, name] => ModuleApi::resolve_route(external_apis, module)?
            .copy_summaries
            .get(name),
        _ => None,
    }
}

fn rewrite_root_with_args(mut err: NonCopyError, rendered: &str) -> NonCopyError {
    if let Some(first) = err.path.first_mut()
        && let Some((_, rest)) = first.split_once('.')
    {
        *first = format!("{rendered}.{rest}");
    } else if err.path.first().map(String::as_str) != Some(rendered) {
        err.path.insert(0, rendered.to_string());
    }
    err
}

fn rewrite_dep_prefix(dep_path: &[String], rendered: &str, has_args: bool) -> Vec<String> {
    let mut prefix = dep_path.to_vec();
    if has_args
        && let Some(first) = prefix.first_mut()
        && let Some((_, rest)) = first.split_once('.')
    {
        *first = format!("{rendered}.{rest}");
    }
    prefix
}

/// Unify a generic pattern type (e.g. `List[Item]` or `Box[T]`) against a
/// concrete argument type (e.g. `List[FileHandle]` or `Box[Session]`).
pub fn unify_type_args(
    pattern: &TypeExpr,
    actual: &TypeExpr,
    generic_names: &HashSet<&str>,
    out: &mut HashMap<String, TypeExpr>,
) {
    visit_type_args(pattern, actual, generic_names, &mut |name, ty| {
        out.entry(name.to_owned()).or_insert_with(|| ty.clone());
    });
}

/// Keep the concrete result of e.g. `duplicate[Item Clone](word)` available
/// to both expression checking and operator lowering.
pub(crate) fn call_result<'a>(
    ret: &TypeExpr,
    generics: &[String],
    params: impl Iterator<Item = Option<&'a TypeExpr>>,
    args: &[CallArg],
    infer: impl Fn(&Expr) -> Option<TypeExpr>,
) -> TypeExpr {
    if generics.is_empty() {
        return ret.clone();
    }
    let names = generics.iter().map(|g| split_generic_param(g).0).collect();
    let mut bindings = HashMap::new();
    for (param, arg) in params.zip(args) {
        if let Some(param) = param
            && let Some(actual) = infer(&arg.value)
        {
            unify_type_args(param, &actual, &names, &mut bindings);
        }
    }
    substitute_type(ret, &bindings)
}

/// Visit every occurrence, including repeated and partially inferred bindings.
pub(crate) fn visit_type_args(
    pattern: &TypeExpr,
    actual: &TypeExpr,
    generic_names: &HashSet<&str>,
    visit: &mut impl FnMut(&str, &TypeExpr),
) {
    match (pattern, actual) {
        (
            TypeExpr::Named {
                path,
                args: pat_args,
                ..
            },
            _,
        ) if path.len() == 1 && pat_args.is_empty() && generic_names.contains(path[0].as_str()) => {
            visit(&path[0], actual);
        }
        (TypeExpr::Optional { inner: pi, .. }, TypeExpr::Optional { inner: ai, .. }) => {
            visit_type_args(pi, ai, generic_names, visit);
        }
        (
            TypeExpr::Named {
                path: pp, args: pa, ..
            },
            TypeExpr::Named {
                path: ap, args: aa, ..
            },
        ) if same_container_or_type(pp, ap) && pa.len() == aa.len() => {
            for (p, a) in pa.iter().zip(aa.iter()) {
                visit_type_args(p, a, generic_names, visit);
            }
        }
        (
            TypeExpr::FnType {
                params: pp,
                ret: pr,
                ..
            },
            TypeExpr::FnType {
                params: ap,
                ret: ar,
                ..
            },
        ) if pp.len() == ap.len() => {
            for (p, a) in pp.iter().zip(ap.iter()) {
                visit_type_args(p, a, generic_names, visit);
            }
            if let (Some(p), Some(a)) = (pr, ar) {
                visit_type_args(p, a, generic_names, visit);
            }
        }
        _ => {}
    }
}

fn same_container_or_type(a: &[String], b: &[String]) -> bool {
    if a == b {
        return true;
    }
    // A matching final segment alone cannot identify the Rust container.
    if is_std_vec_deque(a) || is_std_vec_deque(b) {
        return false;
    }
    match (a.last().map(String::as_str), b.last().map(String::as_str)) {
        (Some("List" | "list" | "Slice"), Some("List" | "list" | "Slice")) => {
            a.len() == 1 && b.len() == 1
        }
        (Some("Map" | "map"), Some("Map" | "map")) => a.len() == 1 && b.len() == 1,
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// Substitute generic parameter bindings into a `TypeExpr`.
pub fn substitute_type(ty: &TypeExpr, bindings: &HashMap<String, TypeExpr>) -> TypeExpr {
    if bindings.is_empty() {
        return ty.clone();
    }
    match ty {
        TypeExpr::Optional { inner, span } => TypeExpr::Optional {
            inner: Box::new(substitute_type(inner, bindings)),
            span: *span,
        },
        TypeExpr::FnType { params, ret, span } => TypeExpr::FnType {
            params: params
                .iter()
                .map(|p| substitute_type(p, bindings))
                .collect(),
            ret: ret.as_ref().map(|r| Box::new(substitute_type(r, bindings))),
            span: *span,
        },
        TypeExpr::Named { path, args, span } => {
            if path.len() == 1
                && args.is_empty()
                && let Some(replacement) = bindings.get(&path[0])
            {
                return replacement.clone();
            }
            TypeExpr::Named {
                path: path.clone(),
                args: args.iter().map(|a| substitute_type(a, bindings)).collect(),
                span: *span,
            }
        }
    }
}
