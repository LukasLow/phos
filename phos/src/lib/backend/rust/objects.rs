//! Lower checked object expressions without a partially valid Rust struct.
//! Required fields use Rust's own uninitialized locals until assigned. Only
//! defaultable fields need a slot distinguishing omission from explicit None.
use super::*;
use crate::object_blocks::{Member, register_extension};
use std::fmt::Write;

type Checked<T> = Result<T, PhosError>;

#[derive(Clone, Copy)]
struct Object<'a> {
    path: &'a str,
    prefix: &'a str,
    shape: &'a Shape,
    // A materialized object may be a new instance or a !with target.
    updating: bool,
    place: Option<&'a str>,
}

impl Object<'_> {
    fn assign(&self, out: &mut String, field: &FieldDecl, value: &str) {
        let n = &field.name;
        if let Some(place) = self.place {
            write!(out, "{place}.{n} = {value}; ").unwrap();
        } else if field.required() {
            write!(out, "{}field_{n} = {value}; ", self.prefix).unwrap();
        } else {
            write!(out, "{}field_{n} = Some({value}); ", self.prefix).unwrap();
        }
    }

    fn literal(&self) -> String {
        let mut out = format!("{} {{ ", self.path);
        for f in &self.shape.fields {
            let n = &f.name;
            write!(out, "{n}: {}field_{n}", self.prefix).unwrap();
            if f.default.is_some() {
                write!(out, ".unwrap_or_else({}::__hl_default_{n})", self.path).unwrap();
            } else if !f.required() {
                out.push_str(".unwrap_or(None)");
            }
            out.push_str(", ");
        }
        out.push('}');
        out
    }
}

fn split_head(expr: &Expr) -> (&Expr, &[CallArg]) {
    match expr {
        Expr::Call { callee, args, .. } => (callee, args),
        _ => (expr, &[]),
    }
}

fn qualify(ty: &mut TypeExpr, api: &ModuleApi, module: &str) {
    match ty {
        TypeExpr::Named { path, args, .. } => {
            if path.len() == 1
                && (api.shapes.contains_key(&path[0])
                    || api.aliases.contains_key(&path[0])
                    || api.enums.contains(&path[0]))
            {
                path.insert(0, module.into());
            }
            for arg in args {
                qualify(arg, api, module);
            }
        }
        TypeExpr::FnType { params, ret, .. } => {
            for param in params {
                qualify(param, api, module);
            }
            if let Some(ret) = ret {
                qualify(ret, api, module);
            }
        }
        TypeExpr::Optional { inner, .. } => qualify(inner, api, module),
    }
}

impl Codegen {
    pub(super) fn import_shapes(&mut self, program: &Program) {
        for imp in &program.imports {
            let Some(api) = self.external_apis.get(imp.local_name()) else {
                continue;
            };
            for (name, shape) in &api.shapes {
                let mut shape = shape.clone();
                for f in &mut shape.fields {
                    qualify(&mut f.ty, api, imp.local_name());
                }
                for p in shape.methods.values_mut().flatten() {
                    if let Some(t) = &mut p.ty {
                        qualify(t, api, imp.local_name());
                    }
                }
                self.shapes
                    .insert(format!("{}::{name}", imp.local_name()), shape);
            }
            for (name, ret) in &api.returns {
                let mut ret = ret.clone();
                qualify(&mut ret, api, imp.local_name());
                self.returns
                    .insert(format!("{}::{name}", imp.local_name()), ret);
            }
            for (name, t) in &api.aliases {
                self.aliases
                    .insert(format!("{}::{name}", imp.local_name()), t.clone());
            }
        }
        // Register on the defining module path first. A from-import may
        // expose the same shape under a different local spelling.
        for imp in &program.from_imports {
            for sym in &imp.symbols {
                if let Some(shape) = self.shapes.get(sym.local_name()).cloned() {
                    self.shapes.insert(
                        format!("{}::{}", program.symbol_module(imp), sym.name),
                        shape,
                    );
                }
            }
        }
        let imported = program.imports.iter().filter_map(|imp| {
            self.external_apis
                .get(imp.local_name())
                .map(|api| (imp, api))
        });
        for (imp, api) in imported {
            for ext in &api.extensions {
                let mut ext = ext.clone();
                for p in &mut ext.params {
                    if let Some(ty) = &mut p.ty {
                        qualify(ty, api, imp.local_name());
                    }
                }
                register_extension(
                    &mut self.shapes,
                    &ext,
                    &self.hl_file,
                    imp.span,
                    &mut self.error,
                );
            }
        }
        for ext in &self.extensions {
            let span = ext.params.first().map(|p| p.span).unwrap_or_default();
            register_extension(&mut self.shapes, ext, &self.hl_file, span, &mut self.error);
        }
        for imp in &program.from_imports {
            for sym in &imp.symbols {
                let key = format!("{}::{}", program.symbol_module(imp), sym.name);
                if let Some(shape) = self.shapes.get(&key).cloned() {
                    self.shapes.insert(sym.local_name().to_owned(), shape);
                }
            }
        }
    }

    pub(super) fn constructor_type(&self, head: &Expr) -> Option<TypeExpr> {
        let (callee, _) = split_head(head);
        let path = match callee {
            Expr::Ident(n, _) => vec![n.clone()],
            _ => {
                let (m, n) = callee.module_member()?;
                vec![m.into(), n.into()]
            }
        };
        self.shapes
            .contains_key(&path.join("::"))
            .then(|| TypeExpr::Named {
                path,
                args: vec![],
                span: head.span(),
            })
    }

    pub(super) fn object_result(&mut self, result: Checked<String>) -> String {
        result.unwrap_or_else(|e| {
            self.error.get_or_insert(e);
            String::new()
        })
    }

    pub(super) fn field_value(&mut self, f: &FieldDecl, expr: &Expr) -> String {
        let raw = self.lower_expr(expr);
        if matches!(f.ty, TypeExpr::Optional { .. })
            && !matches!(expr, Expr::Ident(n, _) if n == "None")
            && !matches!(expr, Expr::Call { callee, .. } if matches!(&**callee, Expr::Ident(n, _) if n == "Some"))
            && !matches!(self.infer_expr_type(expr), Some(TypeExpr::Optional { .. }))
        {
            format!("Some({raw})")
        } else {
            raw
        }
    }

    pub(super) fn lower_constructor(
        &mut self,
        head: &Expr,
        body: &[Stmt],
        span: Span,
    ) -> Checked<String> {
        let (callee, args) = split_head(head);
        let path = self.lower_expr(callee);
        self.construct(&path, args, body, span)
    }

    pub(super) fn construct(
        &mut self,
        path: &str,
        args: &[CallArg],
        body: &[Stmt],
        span: Span,
    ) -> Checked<String> {
        let shape = self.shape(path, span)?;
        let prefix = self.internal_prefix.clone();
        let obj = Object {
            prefix: &prefix,
            path,
            shape: &shape,
            place: None,
            updating: false,
        };
        let mut state = Initialization::default();
        // Preserve argument evaluation order and let Rust coerce field
        // values directly when there is no control flow or method call.
        if body.is_empty() {
            let mut fields = Vec::new();
            for (i, arg) in args.iter().enumerate() {
                let f = state.argument(&shape, arg, i, &self.hl_file)?;
                fields.push(format!("{}: {}", f.name, self.field_value(f, &arg.value)));
            }
            state.complete(&shape, &self.hl_file, span)?;
            for f in &shape.fields {
                if !state.contains(&f.name) {
                    let default = if f.default.is_some() {
                        format!("{path}::__hl_default_{}()", f.name)
                    } else {
                        "None".into()
                    };
                    fields.push(format!("{}: {default}", f.name));
                }
            }
            return Ok(format!("{path} {{ {} }}", fields.join(", ")));
        }
        let mut out = String::from("{ ");
        for f in &shape.fields {
            let init = if f.required() { "" } else { " = None" };
            // Function items must coerce before entering an Option, including
            // when different branches supply different named functions.
            let inner = match &f.ty {
                TypeExpr::Optional { inner, .. } => inner.as_ref(),
                t => t,
            };
            let annotation = if matches!(inner, TypeExpr::FnType { .. })
                || self.aliases.contains_key(&self.lower_type(inner))
            {
                let t = self.lower_type(&f.ty);
                if f.required() {
                    format!(": {t}")
                } else {
                    format!(": Option<{t}>")
                }
            } else {
                String::new()
            };
            write!(out, "let mut {prefix}field_{}{annotation}{init}; ", f.name).unwrap();
        }
        for (i, arg) in args.iter().enumerate() {
            let f = state.argument(&shape, arg, i, &self.hl_file)?;
            obj.assign(&mut out, f, &self.field_value(f, &arg.value));
        }
        let materialized = self.entries(&obj, body, &mut state, &mut out)?;
        state.complete(&shape, &self.hl_file, span)?;
        if materialized {
            write!(out, "{prefix}obj }}").unwrap();
        } else {
            write!(out, "{} }}", obj.literal()).unwrap();
        }
        Ok(out)
    }

    fn shape(&self, path: &str, span: Span) -> Checked<Shape> {
        self.shapes.get(path).cloned().ok_or_else(|| {
            PhosError::new(
                &self.hl_file,
                span,
                format!("Objektblock erwartet einen `type all`-Typ, gefunden `{path}`."),
            )
        })
    }

    pub(super) fn lower_with(&mut self, name: &str, body: &[Stmt], span: Span) -> Checked<String> {
        let read = self
            .scopes
            .iter()
            .zip(&self.read_only)
            .rev()
            .find(|(scope, _)| scope.contains_key(name))
            .is_some_and(|(_, r)| r.contains(name));
        check_with(name, read, &self.hl_file, span)?;
        let ty = self.lookup_var_type(name).ok_or_else(|| {
            PhosError::new(
                &self.hl_file,
                span,
                format!("Unbekannter Objekttyp für `{name}`."),
            )
        })?;
        let path = self.lower_type(&ty);
        let shape = self.shape(&path, span)?;
        let mut out = String::from("{ ");
        let prefix = self.internal_prefix.clone();
        self.entries(
            &Object {
                prefix: &prefix,
                path: &path,
                shape: &shape,
                place: Some(name),
                updating: true,
            },
            body,
            &mut Initialization::default(),
            &mut out,
        )?;
        out.push('}');
        Ok(out)
    }

    fn branch(
        &mut self,
        obj: &Object,
        body: &[Stmt],
        state: &Initialization,
        out: &mut String,
    ) -> Checked<Initialization> {
        let mut arm = state.clone();
        out.push_str("{ ");
        if self.entries(obj, body, &mut arm, out)? {
            // Join paths in the same representation even if just one branch
            // called a method before the enclosing object was complete.
            for f in &obj.shape.fields {
                obj.assign(out, f, &format!("{}obj.{}", obj.prefix, f.name));
            }
        }
        out.push_str("} ");
        Ok(arm)
    }

    /// Returns true if this sequence materialized the object in a new local.
    fn entries(
        &mut self,
        initial: &Object,
        body: &[Stmt],
        state: &mut Initialization,
        out: &mut String,
    ) -> Checked<bool> {
        let local = format!("{}obj", initial.prefix);
        let mut current = *initial;
        for entry in body {
            let obj = &current;
            match entry {
                Stmt::Assign {
                    target,
                    value,
                    span,
                    ..
                } => {
                    let Expr::Ident(n, _) = target else {
                        return Err(PhosError::new(
                            &self.hl_file,
                            *span,
                            "Feldname vor `=` erwartet.",
                        ));
                    };
                    state.assign(obj.shape, n, &self.hl_file, *span)?;
                    let f = obj.shape.field(n).unwrap();
                    obj.assign(out, f, &self.field_value(f, value));
                }
                Stmt::If {
                    branches,
                    else_body,
                    ..
                } => {
                    let mut joined: Option<Initialization> = None;
                    for (cond, body) in branches {
                        write!(out, "if {} ", self.lower_expr(cond)).unwrap();
                        let arm = self.branch(obj, body, state, out)?;
                        out.push_str("else ");
                        if let Some(join) = &mut joined {
                            join.merge(arm);
                        } else {
                            joined = Some(arm);
                        }
                    }
                    let mut fallback =
                        self.branch(obj, else_body.as_deref().unwrap_or_default(), state, out)?;
                    if let Some(join) = joined {
                        fallback.merge(join);
                    }
                    *state = fallback;
                }
                Stmt::Expr { expr, span } => {
                    if self.object_call(obj, expr, *span, state, out)? {
                        current.place = Some(&local);
                    }
                }
                _ => unreachable!("parser restricts object entries"),
            }
        }
        Ok(initial.place.is_none() && current.place.is_some())
    }

    fn object_call(
        &mut self,
        obj: &Object,
        expr: &Expr,
        span: Span,
        state: &mut Initialization,
        out: &mut String,
    ) -> Checked<bool> {
        let (head, block) = match expr {
            Expr::Object { head, body, .. } => (head.as_ref(), Some(body.as_slice())),
            _ => (expr, None),
        };
        let (head, propagate) = match head {
            Expr::Try { expr, .. } => (expr.as_ref(), "?"),
            _ => (head, ""),
        };
        let (callee, args) = split_head(head);
        let file = self.hl_file.clone();
        let error = |msg: &str| PhosError::new(&file, span, msg);
        let Expr::Ident(name, _) = callee else {
            return Err(error("Methodenname erwartet."));
        };
        let member = obj
            .shape
            .resolve(name, block.is_some(), args.len(), &self.hl_file, span)?;
        let params = match member {
            Member::Method(params) => params,
            Member::Field(field) => {
                let body = block.unwrap();
                if !matches!(head, Expr::Ident(..)) {
                    return Err(error("Feldblock ohne Argumentliste erwartet."));
                }
                state.assign(obj.shape, name, &self.hl_file, span)?;
                let path = self.lower_type(&field.ty);
                if obj.updating
                    && let Some(place) = obj.place
                {
                    let target = format!("{place}.{name}");
                    let shape = self.shape(&path, span)?;
                    self.entries(
                        &Object {
                            prefix: obj.prefix,
                            path: &path,
                            shape: &shape,
                            place: Some(&target),
                            updating: true,
                        },
                        body,
                        &mut Initialization::default(),
                        out,
                    )?;
                } else {
                    let value = self.construct(&path, &[], body, span)?;
                    obj.assign(out, field, &value);
                }
                return Ok(false);
            }
        };
        if block.is_none() && !matches!(head, Expr::Call { .. }) {
            return Err(error("Methodenaufruf erwartet."));
        }
        if obj.place.is_none() {
            state.complete(obj.shape, &self.hl_file, span)?;
        }
        let mut values: Vec<_> = args
            .iter()
            .zip(params)
            .map(|(arg, p)| self.lower_call_arg(&arg.value, Some(alias_pass(p, &self.aliases))))
            .collect();
        if let Some(body) = block {
            let p = params.last().unwrap();
            let path = self.lower_type(p.ty.as_ref().unwrap());
            let value = self.construct(&path, &[], body, span)?;
            let prefix = match alias_pass(p, &self.aliases) {
                ParamPass::BorrowRead => "&",
                ParamPass::BorrowMut => "&mut ",
                _ => "",
            };
            values.push(format!("{prefix}{value}"));
        }
        let local = format!("{}obj", obj.prefix);
        let target = if let Some(place) = obj.place {
            place
        } else {
            write!(out, "let mut {local} = {}; ", obj.literal()).unwrap();
            &local
        };
        write!(out, "{target}.{name}({}){propagate}; ", values.join(", ")).unwrap();
        Ok(obj.place.is_none())
    }
}
