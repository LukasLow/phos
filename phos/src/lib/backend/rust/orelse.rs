use crate::ast::{AttachKind, Expr, TypeExpr};
use crate::errors_opt::{is_none_literal, is_none_type, is_optional_type, is_result_type};
use crate::span::Span;
use crate::types_check::is_type_copy;

use super::{Codegen, VarMode, is_copy_type};

enum OrElseWrap {
    Optional { inner: Option<TypeExpr> },
    Result { ok: TypeExpr },
}

impl Codegen {
    fn next_or_slot(&mut self) -> String {
        let idx = self.or_slot_counter;
        self.or_slot_counter += 1;
        format!("__phos_or_slot_{idx}")
    }

    fn resolve_alias_ty(&self, ty: &TypeExpr) -> TypeExpr {
        let mut cur = ty.clone();
        for _ in 0..8 {
            if let TypeExpr::Named { path, args, .. } = &cur
                && args.is_empty()
                && let Some(target) = self.aliases.get(&path.join("::"))
            {
                cur = target.clone();
                continue;
            }
            break;
        }
        cur
    }

    pub(super) fn is_copy_type_ctx(&self, ty: &TypeExpr) -> bool {
        let resolved = self.resolve_alias_ty(ty);
        is_copy_type(&resolved) || is_type_copy(&resolved, &self.type_info, &self.dep_type_infos)
    }

    pub(super) fn is_list_expr_type(&self, expr: &Expr) -> bool {
        self.infer_expr_type(expr)
            .as_ref()
            .is_some_and(|t| is_list_type_expr(&self.resolve_alias_ty(t)))
    }

    fn or_else_wrap(&self, expr: &Expr) -> Option<OrElseWrap> {
        if let Some(ty) = self.infer_expr_type(expr) {
            let resolved = self.resolve_alias_ty(&ty);
            if let Some(inner) = is_optional_type(&resolved) {
                return Some(OrElseWrap::Optional {
                    inner: Some(inner.clone()),
                });
            }
            if let Some((ok, _)) = is_result_type(&resolved) {
                return Some(OrElseWrap::Result { ok: ok.clone() });
            }
            return None;
        }
        if is_none_literal(expr) {
            return Some(OrElseWrap::Optional { inner: None });
        }
        None
    }

    fn or_else_inner_is_copy(&self, expr: &Expr, fallback: &Expr) -> bool {
        let lhs_inner = self.or_else_wrap(expr).and_then(|w| match w {
            OrElseWrap::Optional { inner } => inner,
            OrElseWrap::Result { ok } => Some(ok),
        });
        if lhs_inner.as_ref().is_some_and(|t| self.is_copy_type_ctx(t)) {
            return true;
        }
        self.infer_expr_type(fallback)
            .as_ref()
            .is_some_and(|t| self.is_copy_type_ctx(t))
    }

    fn is_static_field_expr(&self, object: &Expr) -> bool {
        if let Expr::Ident(obj_name, _) = object
            && self.is_local_type_name(obj_name)
        {
            return true;
        }
        if let Expr::ModuleAccess { module, member, .. } = object
            && self.external_apis.get(module).is_some_and(|api| {
                api.enums.contains(member)
                    || api.any_types.contains(member)
                    || api.structs.contains(member)
                    || api.empty_structs.contains(member)
                    || api.newtypes.contains(member)
            })
        {
            return true;
        }
        false
    }

    fn is_rooted_in_declared_var(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Ident(n, _) => n != "None" && self.is_declared(n),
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
            Expr::Try { .. } => self.is_expr_borrowed_ref(expr),
            _ => false,
        }
    }

    pub(super) fn expr_borrows_existing(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Attach { kind, .. } => matches!(kind, AttachKind::Read | AttachKind::Mut),
            Expr::Ident(n, _) => n != "None" && self.is_declared(n),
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
            Expr::Try { .. } => self.is_expr_borrowed_ref(expr),
            Expr::OrElse {
                expr: inner,
                fallback,
                ..
            } => {
                !self.or_else_inner_is_copy(inner, fallback)
                    && (self.expr_borrows_existing(inner) || self.expr_borrows_existing(fallback))
            }
            _ => false,
        }
    }

    fn lower_existing_as_ref(&mut self, expr: &Expr) -> String {
        if self.is_smart_cast_non_copy(expr) {
            let raw = self.lower_expr_raw(expr);
            return format!("({raw}).as_ref().unwrap()");
        }
        match expr {
            Expr::Attach {
                kind: AttachKind::Read,
                ..
            } => self.lower_expr(expr),
            Expr::Attach {
                kind: AttachKind::Mut,
                ..
            } => format!("&*({})", self.lower_expr(expr)),
            Expr::Call { .. } => format!("&*({})", self.lower_expr(expr)),
            Expr::Try { .. } if self.is_expr_borrowed_ref(expr) => self.lower_expr(expr),
            Expr::Index { index, .. } if matches!(index.as_ref(), Expr::Range { .. }) => {
                self.lower_expr(expr)
            }
            Expr::Ident(n, _) => {
                let raw = self.lower_expr(expr);
                match self.lookup_var_mode(n) {
                    VarMode::BorrowRead | VarMode::BorrowMut => format!("&*({raw})"),
                    VarMode::Owned => format!("&({raw})"),
                }
            }
            _ => format!("&({})", self.lower_expr(expr)),
        }
    }

    fn lower_fallback_copy(&mut self, fallback: &Expr, is_unit_result: bool) -> String {
        if is_unit_result && is_none_literal(fallback) {
            return "()".to_string();
        }
        if let Expr::Ident(n, _) = fallback
            && self.is_declared(n)
            && matches!(
                self.lookup_var_mode(n),
                VarMode::BorrowRead | VarMode::BorrowMut
            )
        {
            return format!("*({n})");
        }
        self.lower_expr(fallback)
    }

    /// Lowers `lhs || fallback` for a binding (`display := lhs || fallback`), bare statement,
    /// or `!read` return. Emits local lifetime slots into the enclosing block when a fresh
    /// non-primitive value is combined with a borrowed existing value.
    pub(super) fn lower_or_else_for_binding(
        &mut self,
        expr: &Expr,
        fallback: &Expr,
        span: Span,
        force_borrow: bool,
    ) -> (String, VarMode) {
        let Some(wrap) = self.or_else_wrap(expr) else {
            return (
                self.lower_or_else_fallback_trait(expr, fallback),
                VarMode::Owned,
            );
        };
        let (ok_pat, err_pat, is_unit_result, inner_ty) = match wrap {
            OrElseWrap::Optional { inner } => (
                "Some(__phos_v)",
                "None",
                false,
                inner.or_else(|| self.infer_expr_type(fallback)),
            ),
            OrElseWrap::Result { ok } => {
                let unit = is_none_type(&ok);
                ("Ok(__phos_v)", "Err(_)", unit, Some(ok))
            }
        };

        let is_copy = self.or_else_inner_is_copy(expr, fallback);
        if is_copy && !force_borrow {
            let fb = self.lower_fallback_copy(fallback, is_unit_result);
            if self.expr_borrows_existing(expr) {
                let scrutinee = if let Expr::OrElse {
                    expr: inner,
                    fallback: inner_fb,
                    span: inner_span,
                } = expr
                {
                    let nested = self
                        .lower_or_else_for_binding(inner, inner_fb, *inner_span, true)
                        .0;
                    format!("({nested})")
                } else {
                    self.lower_existing_as_ref(expr)
                };
                return (
                    format!("match {scrutinee} {{ {ok_pat} => *__phos_v, {err_pat} => {fb} }}"),
                    VarMode::Owned,
                );
            }
            let scrutinee = self.lower_expr(expr);
            return (
                format!("match {scrutinee} {{ {ok_pat} => __phos_v, {err_pat} => {fb} }}"),
                VarMode::Owned,
            );
        }

        let lhs_borrows = self.expr_borrows_existing(expr);
        let fb_borrows = self.expr_borrows_existing(fallback);

        if !force_borrow && !lhs_borrows && !fb_borrows {
            let scrutinee = self.lower_expr(expr);
            let fb = if is_unit_result && is_none_literal(fallback) {
                "()".to_string()
            } else {
                self.lower_expr(fallback)
            };
            return (
                format!("match {scrutinee} {{ {ok_pat} => __phos_v, {err_pat} => {fb} }}"),
                VarMode::Owned,
            );
        }

        let is_list_inner = inner_ty
            .as_ref()
            .is_some_and(|t| is_list_type_expr(&self.resolve_alias_ty(t)));
        let coerce = |s: String| {
            if is_list_inner {
                format!("&({s})[..]")
            } else {
                s
            }
        };

        let (scrutinee, ok_arm) = if lhs_borrows {
            let lhs_ref = if let Expr::OrElse {
                expr: inner,
                fallback: inner_fb,
                span: inner_span,
            } = expr
            {
                let nested = self
                    .lower_or_else_for_binding(inner, inner_fb, *inner_span, true)
                    .0;
                format!("({nested})")
            } else {
                self.lower_existing_as_ref(expr)
            };
            (
                lhs_ref,
                format!("{ok_pat} => {}", coerce("__phos_v".into())),
            )
        } else {
            let slot = self.next_or_slot();
            self.emit_line(span, &format!("let {slot};"));
            let lhs_owned = self.lower_expr(expr);
            let slot_ref = coerce(format!("&{slot}"));
            (
                lhs_owned,
                format!("{ok_pat} => {{ {slot} = __phos_v; {slot_ref} }}"),
            )
        };

        let err_arm = if fb_borrows {
            let fb_ref = if let Expr::OrElse {
                expr: inner,
                fallback: inner_fb,
                span: inner_span,
            } = fallback
            {
                self.lower_or_else_for_binding(inner, inner_fb, *inner_span, true)
                    .0
            } else {
                self.lower_existing_as_ref(fallback)
            };
            format!("{err_pat} => {}", coerce(fb_ref))
        } else {
            let slot = self.next_or_slot();
            self.emit_line(span, &format!("let {slot};"));
            let fb_owned = if is_unit_result && is_none_literal(fallback) {
                "()".to_string()
            } else {
                self.lower_expr(fallback)
            };
            let slot_ref = coerce(format!("&{slot}"));
            format!("{err_pat} => {{ {slot} = {fb_owned}; {slot_ref} }}")
        };

        (
            format!("match {scrutinee} {{ {ok_arm}, {err_arm} }}"),
            VarMode::BorrowRead,
        )
    }

    /// Lowers `lhs || fallback` in owned-value expression positions (e.g. owned `return` or
    /// assignment to an owned target). Never inserts a hidden `.clone()`.
    pub(super) fn lower_or_else_expr(&mut self, expr: &Expr, fallback: &Expr) -> String {
        let Some(wrap) = self.or_else_wrap(expr) else {
            return self.lower_or_else_fallback_trait(expr, fallback);
        };
        let (ok_pat, err_pat, is_unit_result) = match wrap {
            OrElseWrap::Optional { .. } => ("Some(__phos_v)", "None", false),
            OrElseWrap::Result { ok } => ("Ok(__phos_v)", "Err(_)", is_none_type(&ok)),
        };

        if self.or_else_inner_is_copy(expr, fallback) {
            let fb = self.lower_fallback_copy(fallback, is_unit_result);
            if self.expr_borrows_existing(expr) {
                let lhs_ref = self.lower_existing_as_ref(expr);
                return format!("match {lhs_ref} {{ {ok_pat} => *__phos_v, {err_pat} => {fb} }}");
            }
            let lhs_owned = self.lower_expr(expr);
            return format!("match {lhs_owned} {{ {ok_pat} => __phos_v, {err_pat} => {fb} }}");
        }

        let lhs = self.lower_expr(expr);
        let fb = if is_unit_result && is_none_literal(fallback) {
            "()".to_string()
        } else {
            self.lower_expr(fallback)
        };
        format!("match {lhs} {{ {ok_pat} => __phos_v, {err_pat} => {fb} }}")
    }

    fn lower_or_else_fallback_trait(&mut self, expr: &Expr, fallback: &Expr) -> String {
        let prelude = self.prelude_path();
        let lhs_ty = self.infer_expr_type(expr);
        let e = self.lower_expr(expr);
        let f = if is_none_literal(fallback)
            && lhs_ty
                .as_ref()
                .is_some_and(|t| is_result_type(t).is_some_and(|(ok, _)| is_none_type(ok)))
        {
            "()".to_string()
        } else {
            self.lower_expr(fallback)
        };
        format!("{prelude}::PhosOr::phos_or_else({e}, || {f})")
    }
}

fn is_list_type_expr(ty: &TypeExpr) -> bool {
    matches!(
        ty,
        TypeExpr::Named { path, args, .. }
            if path.len() == 1
                && matches!(path[0].as_str(), "List" | "list")
                && args.len() == 1
    )
}
