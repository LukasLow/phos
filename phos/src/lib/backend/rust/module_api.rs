//! Exported types, constructors, signatures and re-exports for a Phos module.
use super::*;
use crate::copyability::TypeCopySummary;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct MethodSig {
    pub self_mode: SelfMode,
    pub params: Vec<ParamPass>,
    pub ret: Option<ReturnType>,
}

#[derive(Debug, Clone, Default)]
pub struct ModuleApi {
    pub(crate) contracts: std::collections::BTreeMap<String, Vec<FnDecl>>,
    pub(crate) requirements: crate::requirements::Functions,
    pub(crate) units: crate::units::UnitApi,
    pub structs: HashSet<String>,
    pub empty_structs: HashSet<String>,
    pub field_names: HashMap<String, Vec<String>>,
    pub enums: HashSet<String>,
    pub any_types: HashSet<String>,
    pub newtypes: HashSet<String>,
    pub readonly_newtypes: HashSet<String>,
    pub newtype_bases: HashMap<String, TypeExpr>,
    pub copy_types: HashSet<String>,
    pub drop_types: HashSet<String>,
    pub copy_summaries: HashMap<String, TypeCopySummary>,
    pub(crate) equality: HashMap<String, crate::equality::Summary>,
    // A qualified field can itself be a receiver or a match scrutinee.
    // Share the declaring APIs across re-export paths, including diamonds.
    dependencies: HashMap<String, Arc<ModuleApi>>,
    // Private aliases may appear in public signatures without being addressable by callers.
    pub(crate) private_types: HashMap<String, (String, String)>,
    pub fn_params: HashMap<String, Vec<ParamPass>>,
    pub fn_generics: HashMap<String, Vec<String>>,
    pub fn_param_types: HashMap<String, Vec<Option<TypeExpr>>>,
    pub fn_returns: HashMap<String, Option<ReturnType>>,
    pub method_params: HashMap<String, Vec<ParamPass>>,
    pub type_fn_params: HashMap<(String, String), Vec<ParamPass>>,
    pub type_fn_generics: HashMap<(String, String), Vec<String>>,
    pub type_fn_param_types: HashMap<(String, String), Vec<Option<TypeExpr>>>,
    pub typed_method_generics: HashMap<(String, String), Vec<String>>,
    pub typed_method_param_types: HashMap<(String, String), Vec<Option<TypeExpr>>>,
    pub struct_fields: HashMap<String, HashMap<String, TypeExpr>>,
    pub struct_generics: HashMap<String, Vec<String>>,
    pub enum_variants: HashMap<String, HashMap<String, Vec<TypeExpr>>>,
    pub method_sigs: HashMap<String, MethodSig>,
    pub typed_methods: HashMap<(String, String), MethodSig>,
    pub fn_rets: HashMap<String, Option<TypeExpr>>,
    pub method_rets: HashMap<(Option<String>, String), Option<TypeExpr>>,
    pub method_ret_by_name: HashMap<String, Option<TypeExpr>>,
    pub mut_methods: HashSet<String>,
    pub enum_from_errors: HashMap<String, Vec<TypeExpr>>,
    pub shapes: HashMap<String, Shape>,
    pub extensions: Vec<Extension>,
    pub aliases: HashMap<String, TypeExpr>,
    pub returns: HashMap<String, TypeExpr>,
    pub const_str_values: HashMap<String, String>,
    pub type_info: ModuleTypeInfo,
}

impl ModuleApi {
    pub(crate) fn resolve_route<'a>(
        modules: &'a HashMap<String, Self>,
        route: &str,
    ) -> Option<&'a Self> {
        let mut parts = route.split(':');
        modules.get(parts.next()?)?.follow(parts)
    }

    fn follow<'a>(&self, parts: impl Iterator<Item = &'a str>) -> Option<&Self> {
        let mut api = self;
        for part in parts {
            api = api.dependencies.get(part)?;
        }
        Some(api)
    }

    pub(super) fn receiver_scope(&self) -> Self {
        Self {
            dependencies: self.dependencies.clone(),
            struct_fields: self.struct_fields.clone(),
            struct_generics: self.struct_generics.clone(),
            newtype_bases: self.newtype_bases.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn dependency(&self, route: &str) -> Option<&Self> {
        self.follow(route.split(':'))
    }

    pub(crate) fn field_type(
        &self,
        module: Option<&str>,
        owner: &str,
        args: &[TypeExpr],
        field: &str,
    ) -> Option<TypeExpr> {
        let raw = if field == "value"
            && let Some(base) = self.newtype_bases.get(owner)
        {
            base
        } else {
            self.struct_fields.get(owner)?.get(field)?
        };
        let ty = match module {
            Some(m) => self.qualify_field_type(raw, m, owner),
            None => raw.clone(),
        };
        if args.is_empty() {
            return Some(ty);
        }
        let bindings = self
            .struct_generics
            .get(owner)?
            .iter()
            .zip(args)
            .map(|(g, arg)| {
                (
                    crate::copyability::split_generic_param(g).0.to_owned(),
                    arg.clone(),
                )
            })
            .collect();
        Some(crate::copyability::substitute_type(&ty, &bindings))
    }

    pub(crate) fn dependency_summary(&self, route: &str, name: &str) -> Option<&TypeCopySummary> {
        self.dependency(route)?.copy_summaries.get(name)
    }

    pub(crate) fn qualify_field_type(&self, ty: &TypeExpr, module: &str, owner: &str) -> TypeExpr {
        let generics = self
            .struct_generics
            .get(owner)
            .map(Vec::as_slice)
            .unwrap_or_default();
        crate::copyability::qualify_scoped_type(ty, module, self, generics)
    }

    pub(crate) fn callback_return(&self, ty: TypeExpr) -> Option<TypeExpr> {
        let signature = match ty {
            TypeExpr::Named { path, .. } => match path.as_slice() {
                [name] => self.aliases.get(name)?.clone(),
                [module, name] => {
                    let api = self.dependency(module)?;
                    api.qualify_fn_type(api.aliases.get(name)?, module, name)
                }
                _ => return None,
            },
            other => other,
        };
        match signature {
            TypeExpr::FnType { ret, .. } => ret.map(|ty| *ty),
            _ => None,
        }
    }

    pub(crate) fn function_value_type(&self, name: &str, span: Span) -> Option<TypeExpr> {
        Some(TypeExpr::FnType {
            params: self
                .fn_param_types
                .get(name)?
                .iter()
                .cloned()
                .collect::<Option<_>>()?,
            ret: self
                .fn_returns
                .get(name)?
                .as_ref()
                .map(|r| Box::new(r.ty.clone())),
            span,
        })
    }

    pub(crate) fn qualify_fn_type(&self, ty: &TypeExpr, module: &str, function: &str) -> TypeExpr {
        let generics = self
            .fn_generics
            .get(function)
            .map(Vec::as_slice)
            .unwrap_or_default();
        crate::copyability::qualify_scoped_type(ty, module, self, generics)
    }

    // Use the declaring receiver and method, even if the caller renamed the
    // receiver. Both sets of parameters are bound before module lookup.
    pub(crate) fn qualify_method_return(
        &self,
        module: &str,
        key: &(String, String),
        sig: &mut MethodSig,
    ) {
        let Some(ret) = &mut sig.ret else {
            return;
        };
        let mut generics = self
            .struct_generics
            .get(&key.0)
            .cloned()
            .unwrap_or_default();
        if let Some(params) = self
            .typed_method_generics
            .get(key)
            .or_else(|| self.type_fn_generics.get(key))
        {
            generics.extend_from_slice(params);
        }
        ret.ty = crate::copyability::qualify_scoped_type(&ret.ty, module, self, &generics);
    }

    pub fn from_program(program: &Program) -> Self {
        Self::from_program_with_deps(
            program,
            &HashMap::new(),
            &ModuleTypeInfo::default(),
            &HashMap::new(),
        )
    }

    pub fn from_program_with_deps(
        program: &Program,
        external_apis: &HashMap<String, ModuleApi>,
        type_info: &ModuleTypeInfo,
        dep_type_infos: &HashMap<String, ModuleTypeInfo>,
    ) -> Self {
        Self::from_program_with_shared_deps(
            program,
            external_apis,
            type_info,
            TypeDeps::Owned(dep_type_infos),
        )
    }

    pub(crate) fn from_program_with_shared_deps(
        program: &Program,
        external_apis: &HashMap<String, ModuleApi>,
        type_info: &ModuleTypeInfo,
        dep_type_infos: TypeDeps<'_>,
    ) -> Self {
        Self::build(program, external_apis, type_info, dep_type_infos, false)
    }

    /// The API visible across module boundaries excludes local import bindings.
    pub(crate) fn exported_with_deps(
        program: &Program,
        external_apis: &HashMap<String, ModuleApi>,
        type_info: &ModuleTypeInfo,
        dep_type_infos: &HashMap<String, ModuleTypeInfo>,
    ) -> Self {
        Self::exported_with_shared_deps(
            program,
            external_apis,
            type_info,
            TypeDeps::Owned(dep_type_infos),
        )
    }

    pub(crate) fn exported_with_shared_deps(
        program: &Program,
        external_apis: &HashMap<String, ModuleApi>,
        type_info: &ModuleTypeInfo,
        dep_type_infos: TypeDeps<'_>,
    ) -> Self {
        Self::build(program, external_apis, type_info, dep_type_infos, true)
    }

    fn build(
        program: &Program,
        external_apis: &HashMap<String, ModuleApi>,
        type_info: &ModuleTypeInfo,
        dep_type_infos: TypeDeps<'_>,
        public_only: bool,
    ) -> Self {
        let drop_types = crate::copyability::collect_drop_types(program);
        let mut api = Self {
            contracts: program.contracts.clone(),
            requirements: program.requirements.clone(),
            type_info: type_info.clone(),
            copy_types: type_info.copy_types.clone(),
            drop_types: drop_types.clone(),
            copy_summaries: crate::copyability::build_module_summaries(program, external_apis),
            ..Self::default()
        };
        for (mod_name, dep) in external_apis {
            api.dependencies
                .insert(mod_name.clone(), Arc::new(dep.clone()));
        }
        for imp in &program.from_imports {
            let mod_name = program.symbol_module(imp);
            if let Some(dep) = external_apis.get(mod_name) {
                for sym in &imp.symbols {
                    if public_only && !imp.exported {
                        // Local definitions can depend on these summaries and constants.
                        // Remove the bindings once the definitions have been evaluated.
                        let local = sym.local_name();
                        if let Some(summary) = dep.equality.get(&sym.name) {
                            api.equality.insert(local.to_owned(), summary.clone());
                        }
                        if let Some(ty) = dep.type_info.const_types.get(&sym.name) {
                            api.type_info
                                .const_types
                                .insert(local.to_owned(), ty.clone());
                        }
                        if let Some(value) = dep.const_str_values.get(&sym.name) {
                            api.const_str_values.insert(local.to_owned(), value.clone());
                        }
                        continue;
                    }
                    api.import_symbol(dep, &sym.name, sym.local_name(), Some(mod_name));
                    // A symbol alias loses its module prefix at the use site.
                    // Resolve its field types while their origin is still known.
                    if let Some(fields) = api.struct_fields.get_mut(sym.local_name()) {
                        for ty in fields.values_mut() {
                            *ty = dep.qualify_field_type(ty, mod_name, &sym.name);
                        }
                    }
                    if let Some(variants) = api.enum_variants.get_mut(sym.local_name()) {
                        for ty in variants.values_mut().flatten() {
                            *ty = dep.qualify_field_type(ty, mod_name, &sym.name);
                        }
                    }
                    if let Some(base) = api.newtype_bases.get_mut(sym.local_name()) {
                        *base = dep.qualify_field_type(base, mod_name, &sym.name);
                    }
                    let qualify = |ty: &TypeExpr| dep.qualify_fn_type(ty, mod_name, &sym.name);
                    if let Some(alias) = dep.aliases.get(&sym.name) {
                        api.aliases
                            .insert(sym.local_name().to_owned(), qualify(alias));
                    }
                    if let Some(Some(ret)) = dep.fn_returns.get(&sym.name) {
                        let mut qret = ret.clone();
                        qret.ty = qualify(&ret.ty);
                        api.fn_returns
                            .insert(sym.local_name().to_owned(), Some(qret));
                    }
                    if let Some(ptys) = dep.fn_param_types.get(&sym.name) {
                        let qptys = ptys.iter().map(|opt| opt.as_ref().map(qualify)).collect();
                        api.fn_param_types
                            .insert(sym.local_name().to_owned(), qptys);
                    }
                }
            }
        }
        for name in &drop_types {
            api.copy_types.remove(name);
            api.type_info.copy_types.remove(name);
        }
        for item in &program.items {
            match item {
                Item::Const(c) => {
                    let ty = c
                        .ty
                        .clone()
                        .or_else(|| {
                            infer_const_type(&c.value, &api.type_info.const_types, external_apis)
                        })
                        .unwrap_or_else(|| TypeExpr::Named {
                            path: vec!["int".to_string()],
                            args: vec![],
                            span: c.span,
                        });
                    if is_str_type(&ty)
                        && let Some(s) =
                            eval_const_str(&c.value, &api.const_str_values, external_apis)
                    {
                        api.const_str_values.insert(c.name.clone(), s);
                    }
                    if c.ty.is_none()
                        && let Some(literal) = c.value.number_literal()
                    {
                        api.type_info
                            .untyped_numbers
                            .insert(c.name.clone(), literal);
                    }
                    if let Expr::WideNumber(literal, _) = &c.value
                        && WideNumberKind::from_type(&ty).is_some_and(WideNumberKind::fractional)
                    {
                        api.type_info
                            .fractional_constants
                            .insert(c.name.clone(), literal.clone());
                    }
                    if crate::data_types_check::zero(&c.value) {
                        api.type_info.zero_constants.insert(c.name.clone());
                    }
                    api.type_info.const_types.insert(c.name.clone(), ty);
                }
                Item::Alias(n, ty) => {
                    api.aliases.insert(n.clone(), ty.clone());
                    if crate::types_check::is_type_copy_with_deps(
                        ty,
                        &api.type_info,
                        dep_type_infos,
                    ) {
                        api.copy_types.insert(n.clone());
                    }
                }
                Item::Unit(u) => {
                    if !api.drop_types.contains(&u.name) {
                        api.copy_types.insert(u.name.clone());
                    }
                }
                Item::TypeAll(s) => {
                    api.struct_generics
                        .insert(s.name.clone(), s.generics.clone());
                    api.struct_fields.insert(
                        s.name.clone(),
                        s.fields
                            .iter()
                            .map(|f| (f.name.clone(), f.ty.clone()))
                            .collect(),
                    );
                    if s.is_empty {
                        api.empty_structs.insert(s.name.clone());
                        if !api.drop_types.contains(&s.name) {
                            api.copy_types.insert(s.name.clone());
                        }
                    } else {
                        api.structs.insert(s.name.clone());
                        api.field_names.insert(
                            s.name.clone(),
                            s.fields.iter().map(|f| f.name.clone()).collect(),
                        );
                        api.shapes.insert(
                            s.name.clone(),
                            Shape {
                                fields: s.fields.clone(),
                                methods: HashMap::new(),
                            },
                        );
                    }
                }
                Item::TypeOne(e) => {
                    api.enums.insert(e.name.clone());
                    api.struct_generics
                        .insert(e.name.clone(), e.generics.clone());
                    api.enum_variants.insert(
                        e.name.clone(),
                        e.variants
                            .iter()
                            .map(|v| {
                                (
                                    v.name.clone(),
                                    v.fields.iter().map(|f| f.ty.clone()).collect(),
                                )
                            })
                            .collect(),
                    );
                    if !e.from_errors.is_empty() {
                        api.enum_from_errors.insert(
                            e.name.clone(),
                            e.from_errors.iter().map(|f| f.ty.clone()).collect(),
                        );
                    }
                }
                Item::TypeAny(a) => {
                    api.any_types.insert(a.name.clone());
                    if !api.drop_types.contains(&a.name) {
                        api.copy_types.insert(a.name.clone());
                    }
                }
                Item::TypeNewtype(n) => {
                    api.newtypes.insert(n.name.clone());
                    if n.where_clause.is_some() {
                        api.readonly_newtypes.insert(n.name.clone());
                        api.struct_fields.insert(
                            n.name.clone(),
                            HashMap::from([("value".to_string(), n.base.clone())]),
                        );
                    }
                    api.newtype_bases.insert(n.name.clone(), n.base.clone());
                }
                Item::Fn(_) => {}
            }
        }
        // Newtypes may refer to other newtypes declared later in the module.
        loop {
            api.type_info.copy_types = api.copy_types.clone();
            for item in &program.items {
                if let Item::TypeNewtype(n) = item
                    && !api.drop_types.contains(&n.name)
                    && crate::types_check::is_type_copy_with_deps(
                        &n.base,
                        &api.type_info,
                        dep_type_infos,
                    )
                {
                    api.copy_types.insert(n.name.clone());
                }
            }
            if api.type_info.copy_types.len() == api.copy_types.len() {
                break;
            }
        }
        for item in &program.items {
            let Item::Fn(f) = item else { continue };
            let params: Vec<_> = f
                .params
                .iter()
                .filter(|p| !p.is_self)
                .map(|p| param_pass_mode_with_deps(p, &api.type_info, dep_type_infos))
                .collect();
            let param_types: Vec<Option<TypeExpr>> = f
                .params
                .iter()
                .filter(|p| !p.is_self)
                .map(|p| p.ty.clone())
                .collect();
            let ret = f.ret.as_ref().map(|r| r.ty.clone());
            if let Some(path) = &f.receiver {
                let recv = path.last().unwrap();
                let key = (recv.clone(), f.name.clone());
                let sig = MethodSig {
                    self_mode: f.params.first().map_or(SelfMode::None, Param::self_mode),
                    params: params.clone(),
                    ret: f.ret.clone(),
                };
                if matches!(sig.self_mode, SelfMode::Mut | SelfMode::Take) {
                    api.mut_methods.insert(f.name.clone());
                }
                if f.has_self() {
                    api.method_params.insert(f.name.clone(), params);
                    api.typed_method_generics
                        .insert(key.clone(), f.generics.clone());
                    api.typed_method_param_types
                        .insert(key.clone(), param_types);
                } else {
                    api.type_fn_params.insert(key.clone(), params);
                    api.type_fn_generics.insert(key.clone(), f.generics.clone());
                    api.type_fn_param_types.insert(key.clone(), param_types);
                }
                api.method_sigs.insert(f.name.clone(), sig.clone());
                api.typed_methods.insert(key, sig);
                api.method_rets
                    .insert((Some(recv.clone()), f.name.clone()), ret.clone());
                api.method_ret_by_name.insert(f.name.clone(), ret.clone());
                if let Some(t) = ret {
                    api.returns.insert(format!("{recv}.{}", f.name), t);
                }
                if let Some(shape) = api.shapes.get_mut(recv) {
                    shape.methods.insert(f.name.clone(), f.params.clone());
                }
                if let Some(module) = path.iter().rev().nth(1).cloned().or_else(|| {
                    program
                        .from_imports
                        .iter()
                        .find(|i| i.symbols.iter().any(|s| s.local_name() == recv))
                        .map(|i| program.symbol_module(i).to_owned())
                }) {
                    api.extensions.push(Extension {
                        module,
                        receiver: recv.clone(),
                        method: f.name.clone(),
                        params: f.params.clone(),
                    });
                }
            } else {
                api.fn_params.insert(f.name.clone(), params);
                api.fn_generics.insert(f.name.clone(), f.generics.clone());
                api.fn_param_types.insert(f.name.clone(), param_types);
                api.fn_returns.insert(f.name.clone(), f.ret.clone());
                api.fn_rets.insert(f.name.clone(), ret.clone());
                if let Some(t) = ret {
                    api.returns.insert(f.name.clone(), t);
                }
            }
        }
        api.collect_equality(program);
        if public_only {
            for imp in program.from_imports.iter().filter(|i| !i.exported) {
                for sym in &imp.symbols {
                    let local = sym.local_name();
                    if let Some(origin) = api.type_info.imported_symbols.remove(local)
                        && api.copy_summaries.remove(local).is_some()
                    {
                        api.private_types.insert(local.to_owned(), origin);
                    }
                    api.equality.remove(local);
                    api.type_info.const_types.remove(local);
                    api.const_str_values.remove(local);
                }
            }
        }
        api
    }
    pub fn import_reexport(&mut self, sub_api: &ModuleApi, symbol: &str) {
        self.import_as(sub_api, symbol, symbol);
    }
    pub fn import_as(&mut self, src: &ModuleApi, symbol: &str, local: &str) {
        self.import_symbol(src, symbol, local, None);
    }

    fn import_symbol(&mut self, src: &ModuleApi, symbol: &str, local: &str, origin: Option<&str>) {
        macro_rules! copy_maps {
            ($($field:ident),*) => {
                $(if let Some(value) = src.$field.get(symbol) {
                    self.$field.insert(local.to_owned(), value.clone());
                })*
            }
        }
        macro_rules! copy_sets {
            ($($field:ident),*) => {
                $(if src.$field.contains(symbol) {
                    self.$field.insert(local.to_owned());
                })*
            }
        }
        copy_maps!(
            contracts,
            requirements,
            shapes,
            aliases,
            returns,
            field_names,
            struct_fields,
            struct_generics,
            enum_variants,
            enum_from_errors,
            newtype_bases,
            copy_summaries,
            equality,
            fn_params,
            fn_generics,
            fn_param_types,
            fn_returns,
            fn_rets,
            const_str_values
        );
        if src.type_info.zero_constants.contains(symbol) {
            self.type_info.zero_constants.insert(local.to_owned());
        }
        if let Some(literal) = src.type_info.fractional_constants.get(symbol) {
            self.type_info
                .fractional_constants
                .insert(local.to_owned(), literal.clone());
        }
        if let Some(literal) = src.type_info.untyped_numbers.get(symbol) {
            self.type_info
                .untyped_numbers
                .insert(local.to_owned(), literal.clone());
        }
        if let Some(ty) = src.type_info.const_types.get(symbol) {
            self.type_info
                .const_types
                .insert(local.to_owned(), ty.clone());
        }
        copy_sets!(
            structs,
            empty_structs,
            enums,
            any_types,
            newtypes,
            readonly_newtypes,
            copy_types,
            drop_types
        );
        if src.copy_types.contains(symbol) {
            self.type_info.copy_types.insert(local.to_owned());
        }
        for (key @ (ty, name), sig) in &src.typed_methods {
            if ty == symbol {
                let mut sig = sig.clone();
                if let Some(module) = origin {
                    src.qualify_method_return(module, key, &mut sig);
                }
                self.typed_methods
                    .insert((local.to_owned(), name.clone()), sig.clone());
                self.method_params.insert(name.clone(), sig.params.clone());
                self.method_rets.insert(
                    (Some(local.to_owned()), name.clone()),
                    sig.ret.as_ref().map(|r| r.ty.clone()),
                );
                self.method_ret_by_name
                    .insert(name.clone(), sig.ret.as_ref().map(|r| r.ty.clone()));
                self.method_sigs.insert(name.clone(), sig);
                if src.mut_methods.contains(name) {
                    self.mut_methods.insert(name.clone());
                }
            }
        }
        for ((ty, name), params) in &src.type_fn_params {
            if ty == symbol {
                self.type_fn_params
                    .insert((local.to_owned(), name.clone()), params.clone());
            }
        }
        for ((ty, name), gens) in &src.type_fn_generics {
            if ty == symbol {
                self.type_fn_generics
                    .insert((local.to_owned(), name.clone()), gens.clone());
            }
        }
        for ((ty, name), ptys) in &src.type_fn_param_types {
            if ty == symbol {
                self.type_fn_param_types
                    .insert((local.to_owned(), name.clone()), ptys.clone());
            }
        }
        for ((ty, name), gens) in &src.typed_method_generics {
            if ty == symbol {
                self.typed_method_generics
                    .insert((local.to_owned(), name.clone()), gens.clone());
            }
        }
        for ((ty, name), ptys) in &src.typed_method_param_types {
            if ty == symbol {
                self.typed_method_param_types
                    .insert((local.to_owned(), name.clone()), ptys.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliased_reexport_preserves_shape_and_passing_mode() {
        let span = Span::point(1, 1);
        let mut source = ModuleApi::default();
        source.structs.insert("Widget".into());
        source.shapes.insert("Widget".into(), Shape::default());
        source.typed_methods.insert(
            ("Widget".into(), "update".into()),
            MethodSig {
                self_mode: SelfMode::Mut,
                params: vec![ParamPass::BorrowRead],
                ret: None,
            },
        );
        let mut exported = ModuleApi::default();
        exported.import_as(&source, "Widget", "Button");
        assert!(exported.shapes.contains_key("Button"));
        assert_eq!(
            exported.typed_methods[&("Button".into(), "update".into())].self_mode,
            SelfMode::Mut
        );
        let param = Param {
            name: "button".into(),
            is_self: false,
            ty: Some(TypeExpr::Named {
                path: vec!["Button".into()],
                args: vec![],
                span,
            }),
            attach: None,
            span,
        };
        assert_eq!(param_pass_mode(&param), ParamPass::BorrowRead);
        assert_eq!(
            param_pass_mode(&Param {
                attach: Some(AttachKind::Mut),
                ..param
            }),
            ParamPass::BorrowMut
        );
    }
}
