//! Pass one statically typed, capture-free method adapter per requirement.
//! This works even when the consumer and the type live in unrelated crates.
use super::*;
use crate::requirements::Need;

fn witness(index: usize) -> String {
    format!("__phos_method_{index}")
}
impl Codegen {
    pub(super) fn needs(&self) -> &[Need] {
        if self.current_owner_type.is_some() {
            return &[];
        }
        self.requirements
            .get(&self.current_fn_name)
            .map_or(&[], Vec::as_slice)
    }
    pub(super) fn structural_signature(&self, f: &FnDecl, params: &mut Vec<String>) -> String {
        if f.receiver.is_some() || f.generics.is_empty() {
            return format_generics(&f.generics);
        }
        let mut inferred = Vec::new();
        for (index, req) in self.needs().iter().enumerate() {
            if req.operator.is_some() {
                continue;
            }
            // Only the receiver lifetime flows into the borrowed result.
            let lifetime = if req.result_borrow.is_some() {
                "'__phos_receiver "
            } else {
                ""
            };
            let binder = if lifetime.is_empty() {
                ""
            } else {
                "for<'__phos_receiver> "
            };
            let mut types = vec![format!(
                "&{lifetime}{}{}",
                if req.mutable { "mut " } else { "" },
                req.generic
            )];
            for p in &req.params {
                let ty = p.ty.as_ref().unwrap();
                types.push(
                    match param_pass_mode_ctx(p, &self.type_info, &self.dep_type_infos) {
                        ParamPass::BorrowRead => self.read_type(ty),
                        ParamPass::BorrowMut => format!("&mut {}", self.lower_type(ty)),
                        _ => self.lower_type(ty),
                    },
                );
            }
            let ret = if req.display_result {
                let output = format!("__PhosOutput{index}");
                inferred.push(format!("{output}: {}::PhosShow", self.prelude_path()));
                output
            } else {
                req.result
                    .as_ref()
                    .map(|ty| self.lower_return_type(ty, req.result_borrow, lifetime))
                    .unwrap_or_else(|| "()".into())
            };
            params.push(format!(
                "{}: impl {binder}Fn({}) -> {ret} + Copy",
                witness(index),
                types.join(", ")
            ));
        }
        let generics = f
            .generics
            .iter()
            .map(|g| {
                let (ty, bounds) = g.split_once(": ").unwrap_or((g, ""));
                let mut native = bounds
                    .split(" & ")
                    .filter(|b| matches!(*b, "Ord" | "Clone"))
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                native.extend(
                    self.needs()
                        .iter()
                        .filter(|n| n.generic == ty)
                        .filter_map(|n| n.operator.map(|op| op.bound())),
                );
                native.sort();
                native.dedup();
                if native.is_empty() {
                    ty.into()
                } else {
                    format!("{ty}: {}", native.join(" + "))
                }
            })
            .chain(inferred)
            .collect::<Vec<_>>();
        format_generics(&generics)
    }
    pub(super) fn witness_for(&self, object: &Expr, method: &str) -> Option<usize> {
        let object = match object {
            Expr::Attach { expr, .. } => expr.as_ref(),
            _ => object,
        };
        let TypeExpr::Named { path, .. } = self.infer_expr_type(object)? else {
            return None;
        };
        self.needs()
            .iter()
            .position(|r| path.len() == 1 && r.generic == path[0] && r.method == method)
    }
    pub(super) fn structural_call(&mut self, callee: &Expr, args: &[CallArg]) -> Option<String> {
        if self.needs().is_empty() {
            return None;
        }
        let Expr::Field { object, field, .. } = callee else {
            return None;
        };
        let idx = self.witness_for(object, field)?;
        let req = self.needs()[idx].clone();
        let receiver = if req.mutable {
            ParamPass::BorrowMut
        } else {
            ParamPass::BorrowRead
        };
        let borrowed = if req.mutable
            && let Expr::Ident(n, _) = object.as_ref()
            && self.lookup_var_mode(n) == VarMode::BorrowMut
        {
            format!("&mut *{n}")
        } else {
            self.lower_call_arg(object, Some(receiver))
        };
        let mut values = vec![borrowed];
        for (arg, param) in args.iter().zip(req.params) {
            let pass = param_pass_mode_ctx(&param, &self.type_info, &self.dep_type_infos);
            values.push(self.lower_call_arg(&arg.value, Some(pass)));
        }
        Some(format!("{}({})", witness(idx), values.join(", ")))
    }
    pub(super) fn add_witnesses(
        &self,
        callee: &Expr,
        args: &[CallArg],
        rendered: &mut Vec<String>,
    ) {
        let required = match callee {
            Expr::Ident(n, _) => self.requirements.get(n),
            Expr::ModuleAccess { module, member, .. } => self
                .external_apis
                .get(module)
                .and_then(|a| a.requirements.get(member)),
            _ => None,
        };
        for req in required.into_iter().flatten() {
            if req.operator.is_some() {
                continue;
            }
            if let Some(idx) = args
                .get(req.slot)
                .and_then(|a| self.witness_for(&a.value, &req.method))
            {
                rendered.push(witness(idx));
                continue;
            }
            if req.result_borrow.is_some()
                && let Some(ty) = args
                    .get(req.slot)
                    .and_then(|arg| self.infer_expr_type(&arg.value))
            {
                // A method item preserves the receiver lifetime and exact signature.
                rendered.push(format!("<{}>::{}", self.lower_type(&ty), req.method));
                continue;
            }
            let args = (0..req.params.len())
                .map(|i| format!("arg{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            rendered.push(format!(
                "|receiver, {args}| receiver.{}({args})",
                req.method
            ));
        }
    }
}
