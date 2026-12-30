//! Structural method requirements. Keep the public calling convention deterministic
//! and propagate it through generic forwarding functions, including re-exports.
use crate::{
    ast::*,
    codegen::ModuleApi,
    fingerprint::canonical_type,
    span::{PhosError, Span},
};
use std::collections::{BTreeMap, HashMap};
mod scan;

pub(crate) type Functions = BTreeMap<String, Vec<Need>>;
#[derive(Clone, Debug)]
pub(crate) struct Need {
    pub slot: usize,
    pub generic: String,
    pub method: String,
    pub operator: Option<Operator>,
    pub mutable: bool,
    pub params: Vec<Param>,
    pub result: Option<TypeExpr>,
    pub result_borrow: Option<AttachKind>,
    pub display_result: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Operator {
    Compare,
    Equal,
    Arithmetic,
    Integer,
    Clone,
}
impl Operator {
    pub fn bound(self) -> String {
        match self {
            Self::Compare => "PartialOrd".into(),
            Self::Equal => "PartialEq".into(),
            Self::Clone => "Clone".into(),
            Self::Arithmetic => "phos_runtime::prelude::Arithmetic".into(),
            Self::Integer => "phos_runtime::prelude::Integer".into(),
        }
    }
}
impl Need {
    fn compatible(&self, other: &Self) -> bool {
        self.mutable == other.mutable
            && self.result_borrow == other.result_borrow
            && self.result.as_ref().map(canonical_type) == other.result.as_ref().map(canonical_type)
            && self.params.len() == other.params.len()
            && self.params.iter().zip(&other.params).all(|(a, b)| {
                a.attach == b.attach
                    && a.ty.as_ref().map(canonical_type) == b.ty.as_ref().map(canonical_type)
            })
    }
}
fn name(ty: &TypeExpr) -> Option<&str> {
    if let TypeExpr::Named { path, args, .. } = ty
        && path.len() == 1
        && args.is_empty()
    {
        Some(&path[0])
    } else {
        None
    }
}
struct Scan<'a> {
    file: &'a str,
    func: &'a FnDecl,
    slots: HashMap<&'a str, (usize, &'a str)>,
    bindings: Vec<(String, Option<TypeExpr>)>,
    needs: Vec<Need>,
    local: &'a Functions,
    imports: &'a HashMap<String, ModuleApi>,
}
impl Scan<'_> {
    fn insert(&mut self, need: Need, span: Span) -> Result<(), PhosError> {
        if let Some(old) = self.needs.iter().find(|r| {
            r.generic == need.generic && r.method == need.method && r.operator == need.operator
        }) {
            if !old.compatible(&need) {
                return Err(PhosError::new(
                    self.file,
                    span,
                    format!(
                        "Widersprüchliche Anforderungen an `{}.{}`.",
                        need.generic, need.method
                    ),
                ));
            }
        } else {
            self.needs.push(need);
        }
        Ok(())
    }
}

pub(crate) fn analyze(
    program: &mut Program,
    imports: &HashMap<String, ModuleApi>,
    file: &str,
) -> Result<(), PhosError> {
    let _timing = crate::timings::span("type-analysis");
    let mut known = Functions::new();
    let mut contracts = program.contracts.clone();
    for imp in &program.from_imports {
        if let Some(dep) = imports.get(program.symbol_module(imp)) {
            for sym in &imp.symbols {
                if let Some(req) = dep.requirements.get(&sym.name) {
                    known.insert(sym.local_name().into(), req.clone());
                }
                if let Some(methods) = dep.contracts.get(&sym.name) {
                    contracts.insert(sym.local_name().into(), methods.clone());
                }
            }
        }
    }
    let functions: Vec<_> = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fn(f) if !f.generics.is_empty() && f.receiver.is_none() => Some(f),
            _ => None,
        })
        .collect();
    // Only add new requirements. A recursive forwarding cycle stabilises once
    // every (function, type parameter, method) has been encountered.
    loop {
        let mut changed = false;
        for &func in &functions {
            let mut scan = Scan {
                file,
                func,
                slots: HashMap::new(),
                bindings: Vec::new(),
                needs: known.get(&func.name).cloned().unwrap_or_default(),
                local: &known,
                imports,
            };
            let before = scan.needs.len();
            for generic in &func.generics {
                let (ty, bounds) = generic.split_once(": ").unwrap_or((generic, ""));
                let mut first = None;
                for (idx, param) in func.params.iter().enumerate() {
                    if param.ty.as_ref().and_then(name) == Some(ty) {
                        let slot = *first.get_or_insert(idx);
                        scan.slots.insert(&param.name, (slot, ty));
                    }
                }
                for bound in bounds
                    .split(" & ")
                    .filter(|b| !matches!(*b, "" | "Clone" | "Ord"))
                {
                    let methods = contracts.get(bound).ok_or_else(|| {
                        PhosError::new(file, func.span, format!("Unbekannter Contract `{bound}`."))
                    })?;
                    let slot = first.ok_or_else(|| {
                        PhosError::new(
                            file,
                            func.span,
                            format!(
                                "Für `{bound}` wird ein direkter Parameter vom Typ `{ty}` benötigt."
                            ),
                        )
                    })?;
                    for method in methods {
                        scan.insert(
                            Need {
                                slot,
                                generic: ty.into(),
                                operator: None,
                                display_result: false,
                                method: method.name.clone(),
                                mutable: method.params[0].attach == Some(AttachKind::Mut),
                                params: method.params[1..].to_vec(),
                                result: method.ret.as_ref().map(|r| r.ty.clone()),
                                result_borrow: method.ret.as_ref().and_then(|r| match r.attach {
                                    attach @ Some(AttachKind::Read | AttachKind::Mut) => attach,
                                    _ => None,
                                }),
                            },
                            func.span,
                        )?;
                    }
                }
            }
            if !scan.slots.is_empty() {
                scan.block(&func.body)?;
            }
            if scan.needs.len() != before {
                scan.needs.sort_by(|a, b| {
                    (&a.generic, &a.method, a.operator).cmp(&(&b.generic, &b.method, b.operator))
                });
                known.insert(func.name.clone(), scan.needs);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    program.requirements = known;
    Ok(())
}

/// Requirements form part of the caller ABI. Source positions and argument
/// identifiers do not, so moving a declaration must not invalidate consumers.
pub(crate) fn signature(functions: &Functions) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for (function, needs) in functions {
        for req in needs {
            let inputs: Vec<_> = req
                .params
                .iter()
                .map(|p| crate::api::annotated(p.ty.as_ref().unwrap(), p.attach, true))
                .collect();
            writeln!(
                out,
                "{function}/{} {}.{} {:?} {} ({}) -> {:?} {}",
                req.slot,
                req.generic,
                req.method,
                req.operator,
                req.mutable,
                inputs.join(","),
                req.result
                    .as_ref()
                    .map(|ty| crate::api::annotated(ty, req.result_borrow, false)),
                req.display_result
            )
            .unwrap();
        }
    }
    out
}
