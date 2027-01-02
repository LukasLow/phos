use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::ast::*;
use crate::ownership::is_primitive_copy_type;
use crate::span::{SourceMap, Span};
use crate::types_check::{
    ExtensionTraitSpec, ModuleTypeInfo, is_builtin_copy_type_name, is_type_copy, is_type_float,
};

use crate::errors_opt::{
    SmartCastTarget, always_exits, extract_is_none_targets, extract_not_none_targets,
    is_explicit_err, is_explicit_ok, is_explicit_some, is_nested_optional, is_none_literal,
    is_none_type, is_optional_type, is_result_type, resolve_enum_from_edges,
};
use crate::object_blocks::{Extension, Initialization, Shape, check_with};
use crate::span::PhosError;

mod concurrency;
#[path = "objects.rs"]
mod object_codegen;
mod orelse;
mod structural;

// The synthetic AST marker enters the timed test executable fingerprint.
// Bump this when its generated clock semantics change, so prior binaries
// without the updated timing behavior are not reused.
pub(crate) const TIMED_TEST_CLOCK_INTRINSIC: &str = "#test_clock_v3";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamPass {
    Value,
    BorrowRead,
    BorrowMut,
    OwnedMove,
}

mod module_api;
pub use module_api::{MethodSig, ModuleApi};

/// Generated C code and link metadata collected from `def!c` functions (`extern` + `c(...)` blocks).
#[derive(Debug, Clone, Default)]
pub struct CUnit {
    pub includes: Vec<String>,
    pub c_files: Vec<String>,
    pub static_archives: Vec<String>,
    pub dynamic_libs: Vec<String>,
    pub functions: Vec<CFunction>,
}

#[derive(Debug, Clone)]
pub struct CFunction {
    pub symbol: String,
    pub signature: String,
    pub body: String,
    pub hl_file: String,
    pub hl_start_line: usize,
}

impl CUnit {
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty() && self.c_files.is_empty()
    }

    pub fn merge(&mut self, other: CUnit) {
        for x in other.includes {
            if !self.includes.contains(&x) {
                self.includes.push(x);
            }
        }
        for x in other.c_files {
            if !self.c_files.contains(&x) {
                self.c_files.push(x);
            }
        }
        for x in other.static_archives {
            if !self.static_archives.contains(&x) {
                self.static_archives.push(x);
            }
        }
        for x in other.dynamic_libs {
            if !self.dynamic_libs.contains(&x) {
                self.dynamic_libs.push(x);
            }
        }
        self.functions.extend(other.functions);
    }

    pub fn render_c_source(&self, extra_protos: &[String]) -> String {
        let mut out = String::new();
        out.push_str("#include <stdint.h>\n");
        out.push_str("#include <stddef.h>\n");
        out.push_str("#include <stdbool.h>\n");
        for inc in &self.includes {
            out.push_str(inc);
            out.push('\n');
        }
        out.push_str("\ntypedef struct { uint8_t *data; size_t len; } phos_bytes_t;\n\n");
        for proto in extra_protos {
            out.push_str(proto);
            out.push('\n');
        }
        if !extra_protos.is_empty() {
            out.push('\n');
        }
        for f in &self.functions {
            out.push_str(&format!("{} {{\n", f.signature));
            out.push_str(&format!("#line {} {:?}\n", f.hl_start_line, f.hl_file));
            out.push_str(&f.body);
            if !f.body.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("}\n\n");
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ResolvedTarget {
    Core,
    /// Stdlib package name, e.g. `"math"` -> Rust crate `phos_std_math`
    Std(String),
    /// Local module canonical Rust id, e.g. `"httpapi__types__user"`, `"httpapi"`, `"model"`
    Local(String),
}

impl ResolvedTarget {
    pub fn rust_crate_name(&self) -> Option<String> {
        match self {
            ResolvedTarget::Core => None,
            ResolvedTarget::Std(pkg) => Some(format!("phos_std_{pkg}")),
            ResolvedTarget::Local(id) => Some(id.clone()),
        }
    }

    pub fn hmod_ident(&self) -> Option<String> {
        match self {
            ResolvedTarget::Core => None,
            ResolvedTarget::Std(pkg) => Some(format!("__hmod_std_{pkg}")),
            ResolvedTarget::Local(id) => Some(format!("__hmod_local_{id}")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedModuleImport {
    pub local_name: String,
    pub target: ResolvedTarget,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ResolvedFromImport {
    pub exported: bool,
    pub target: ResolvedTarget,
    pub symbols: Vec<ImportedSymbol>,
    pub span: Span,
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedImports {
    pub modules: Vec<ResolvedModuleImport>,
    pub from_imports: Vec<ResolvedFromImport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmitKind {
    Crate { is_lib: bool },
    InlineModule,
    ProdEntry { is_lib: bool },
    StdRoot,
    StdSubmodule,
}

pub struct CodegenOutput {
    pub rust_source: String,
    pub source_map: SourceMap,
    pub c_unit: CUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VarMode {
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
pub fn generate_with_context(
    module_prefix: &str,
    program: &Program,
    (hl_file, hl_source): (&str, &str),
    rs_file: &str,
    resolved_imports: &ResolvedImports,
    all_apis: &HashMap<ResolvedTarget, ModuleApi>,
    emit_kind: EmitKind,
) -> Result<CodegenOutput, String> {
    let _timing = crate::timings::span("codegen");
    let base_dir = Path::new(hl_file)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    let mut internal_prefix = String::from("__hl_");
    while hl_source.contains(&internal_prefix) {
        internal_prefix.push('_');
    }
    let mut cg = Codegen {
        any_types: Default::default(),
        event_handlers: Default::default(),
        newtypes: Default::default(),
        readonly_newtypes: Default::default(),
        type_info: all_apis
            .get(&ResolvedTarget::Local(module_prefix.to_owned()))
            .map(|api| api.type_info.clone())
            .unwrap_or_default(),
        dep_type_infos: Default::default(),
        struct_fields: Default::default(),
        struct_generics: Default::default(),
        enum_variants: Default::default(),
        method_sigs: Default::default(),
        typed_methods: Default::default(),
        local_const_str_values: Default::default(),
        current_fn_ret: Default::default(),
        borrowed_vars: Default::default(),
        smart_casts: Default::default(),
        task_error: Default::default(),
        task_inputs: Default::default(),
        type_fn_params: Default::default(),

        internal_prefix,
        module_prefix: module_prefix.replace(['-', '/', ':'], "_"),
        hl_file: hl_file.to_string(),
        base_dir,
        out: String::new(),
        rs_line: 1,
        indent: 0,
        source_map: SourceMap::new(hl_file, hl_source, rs_file),
        c_unit: CUnit::default(),
        extensions: vec![],
        shapes: HashMap::new(),
        aliases: HashMap::new(),
        returns: HashMap::new(),
        read_only: Vec::new(),
        error: None,
        scopes: Vec::new(),
        var_types: Vec::new(),
        var_modes: Vec::new(),
        structs: HashSet::new(),
        empty_structs: HashSet::new(),
        field_names: HashMap::new(),
        enums: HashSet::new(),
        converting_errors: HashSet::new(),
        copy_summaries: HashMap::new(),
        equality: HashMap::new(),
        requirements: Default::default(),
        fn_params: HashMap::new(),
        fn_param_types: HashMap::new(),
        fn_generics: HashMap::new(),
        fn_returns: HashMap::new(),
        method_params: HashMap::new(),
        external_apis: HashMap::new(),
        receiver_scope: ModuleApi::default(),
        resolved_imports: resolved_imports.clone(),
        current_enum: None,
        current_owner_type: None,
        current_fn_name: String::new(),
        current_timed_test: false,
        current_fn_returns_result: false,
        current_fn_returns_unit_result: false,
        c_block_counter: 0,
        or_slot_counter: 0,
        emitted_rs_externs: HashSet::new(),
        emit_kind,
    };

    cg.collect_symbols(program, all_apis);
    cg.emit_program(program);
    cg.source_map.add_origins(hl_file, program);

    if let Some(e) = cg.error {
        return Err(e.render(hl_source));
    }
    Ok(CodegenOutput {
        rust_source: cg.out,
        source_map: cg.source_map,
        c_unit: cg.c_unit,
    })
}

// The Phos lexer only accepts ASCII identifiers. Keep this Rust-only entry point inaccessible.
const REFINED_NEWTYPE_CTOR: &str = "__hl_new_λ";

// The Rust-facing type can use a spelling from Shape. Keep the declaring
// type alongside it for method lookup, without emitting internal routes.
struct BindingType {
    ty: Option<TypeExpr>,
    receiver: Option<TypeExpr>,
}

struct Codegen {
    any_types: HashSet<String>,
    event_handlers: HashMap<String, Vec<String>>,
    newtypes: HashSet<String>,
    readonly_newtypes: HashSet<String>,
    type_info: ModuleTypeInfo,
    dep_type_infos: HashMap<String, ModuleTypeInfo>,
    struct_fields: HashMap<String, HashMap<String, TypeExpr>>,
    struct_generics: HashMap<String, Vec<String>>,
    enum_variants: HashMap<String, HashMap<String, Vec<TypeExpr>>>,
    method_sigs: HashMap<String, MethodSig>,
    typed_methods: HashMap<(String, String), MethodSig>,
    local_const_str_values: HashMap<String, String>,
    current_fn_ret: Option<ReturnType>,
    borrowed_vars: Vec<HashSet<String>>,
    smart_casts: Vec<HashMap<SmartCastTarget, TypeExpr>>,
    task_error: String,
    task_inputs: Option<std::collections::BTreeSet<String>>,

    internal_prefix: String,
    extensions: Vec<Extension>,
    shapes: HashMap<String, Shape>,
    aliases: HashMap<String, TypeExpr>,
    returns: HashMap<String, TypeExpr>,
    read_only: Vec<HashSet<String>>,
    error: Option<PhosError>,
    module_prefix: String,
    hl_file: String,
    base_dir: PathBuf,
    out: String,
    rs_line: usize,
    indent: usize,
    source_map: SourceMap,
    c_unit: CUnit,
    scopes: Vec<HashMap<String, bool>>,
    var_types: Vec<HashMap<String, BindingType>>,
    var_modes: Vec<HashMap<String, VarMode>>,
    structs: HashSet<String>,
    empty_structs: HashSet<String>,
    field_names: HashMap<String, Vec<String>>,
    enums: HashSet<String>,
    converting_errors: HashSet<String>,
    requirements: crate::requirements::Functions,
    fn_params: HashMap<String, Vec<ParamPass>>,
    fn_param_types: HashMap<String, Vec<Option<TypeExpr>>>,
    fn_generics: HashMap<String, Vec<String>>,
    fn_returns: HashMap<String, Option<ReturnType>>,
    method_params: HashMap<String, Vec<ParamPass>>,
    type_fn_params: HashMap<(String, String), Vec<ParamPass>>,
    copy_summaries: HashMap<String, crate::copyability::TypeCopySummary>,
    equality: HashMap<String, crate::equality::Summary>,
    external_apis: HashMap<String, ModuleApi>,
    receiver_scope: ModuleApi,
    resolved_imports: ResolvedImports,
    current_enum: Option<String>,
    current_owner_type: Option<String>,
    current_fn_name: String,
    current_timed_test: bool,
    current_fn_returns_result: bool,
    current_fn_returns_unit_result: bool,
    c_block_counter: usize,
    or_slot_counter: usize,
    emitted_rs_externs: HashSet<String>,
    emit_kind: EmitKind,
}

impl Codegen {
    fn prelude_path(&self) -> &'static str {
        "phos_runtime::prelude"
    }

    fn can_derive_clone(&self, name: &str) -> bool {
        !matches!(
            self.copy_summaries.get(name),
            Some(crate::copyability::TypeCopySummary::NonCopy(..))
        )
    }

    fn can_derive_equality(&self, name: &str) -> bool {
        self.equality
            .get(name)
            .is_none_or(|summary| summary.function_path().is_none())
    }

    fn data_derive(&self, name: &str) -> &'static str {
        match (self.can_derive_clone(name), self.can_derive_equality(name)) {
            (true, true) => "#[derive(Debug, Clone, PartialEq)]",
            (false, true) => "#[derive(Debug, PartialEq)]",
            (true, false) => "#[derive(Debug, Clone)]",
            (false, false) => "#[derive(Debug)]",
        }
    }

    fn collect_symbols(
        &mut self,
        program: &Program,
        all_apis: &HashMap<ResolvedTarget, ModuleApi>,
    ) {
        for (topic, handler) in program.event_subscribers() {
            self.event_handlers
                .entry(topic.to_owned())
                .or_default()
                .push(handler.to_owned());
        }
        for imp in &self.resolved_imports.modules {
            if let Some(api) = all_apis.get(&imp.target) {
                self.external_apis
                    .insert(imp.local_name.clone(), api.clone());
                self.dep_type_infos
                    .insert(imp.local_name.clone(), api.type_info.clone());
            }
        }
        let mut visible_apis = self.external_apis.clone();
        for (ast_imp, imp) in program
            .from_imports
            .iter()
            .zip(&self.resolved_imports.from_imports)
        {
            if let Some(api) = all_apis.get(&imp.target) {
                visible_apis
                    .entry(program.symbol_module(ast_imp).to_string())
                    .or_insert_with(|| api.clone());
                for sym in &imp.symbols {
                    self.type_info.imported_symbols.insert(
                        sym.local_name().to_owned(),
                        (program.symbol_module(ast_imp).to_owned(), sym.name.clone()),
                    );
                    if api.copy_types.contains(&sym.name) {
                        self.type_info
                            .copy_types
                            .insert(sym.local_name().to_owned());
                    }
                }
            }
        }
        let mut own = ModuleApi::from_program_with_deps(
            program,
            &visible_apis,
            &self.type_info,
            &self.dep_type_infos,
        );
        // Preserve qualified symbol fields before importing the Rust-facing
        // spellings. A from-import contributes a route, not a visible module.
        self.receiver_scope = own.receiver_scope();
        for imp in &self.resolved_imports.from_imports {
            if let Some(api) = all_apis.get(&imp.target) {
                for sym in &imp.symbols {
                    own.import_as(api, &sym.name, sym.local_name());
                }
            }
        }
        for item in &program.items {
            if let Item::Fn(f) = item
                && let Some(path) = &f.receiver
                && let [recv] = path.as_slice()
                && let Some(shape) = own.shapes.get_mut(recv)
            {
                shape.methods.insert(f.name.clone(), f.params.clone());
            }
        }
        own.type_info.copy_types = own.copy_types.clone();
        self.structs = own.structs;
        self.enums = own.enums;
        self.converting_errors = own.enum_from_errors.into_keys().collect();
        self.copy_summaries = own.copy_summaries;
        self.equality = own.equality;
        self.any_types = own.any_types;
        self.empty_structs = own.empty_structs;
        self.field_names = own.field_names;
        self.newtypes = own.newtypes;
        self.readonly_newtypes = own.readonly_newtypes;
        self.struct_fields = own.struct_fields;
        self.struct_generics = own.struct_generics;
        self.enum_variants = own.enum_variants;
        self.requirements = own.requirements;
        self.fn_params = own.fn_params;
        self.fn_param_types = own.fn_param_types;
        self.fn_generics = own.fn_generics;
        self.fn_returns = own.fn_returns;
        self.method_params = own.method_params;
        self.method_sigs = own.method_sigs;
        self.typed_methods = own.typed_methods;
        self.type_fn_params = own.type_fn_params;
        self.shapes = own.shapes;
        self.returns = own.returns;
        // Unqualified receiver methods were already attached to the local
        // shape above. Only qualified extensions still need registration.
        self.extensions = own
            .extensions
            .into_iter()
            .filter(|ext| {
                program.items.iter().any(|item| {
                    matches!(item, Item::Fn(f)
                if f.name == ext.method && f.receiver.as_ref().is_some_and(|path|
                    path.len() > 1 && path.last() == Some(&ext.receiver)))
                })
            })
            .collect();
        self.aliases = own.aliases;
        self.type_info = own.type_info;
        self.local_const_str_values = own.const_str_values;
        for ext in self
            .resolved_imports
            .modules
            .iter()
            .map(|imp| &imp.target)
            .chain(
                self.resolved_imports
                    .from_imports
                    .iter()
                    .map(|imp| &imp.target),
            )
            .filter_map(|target| all_apis.get(target))
        {
            for (k, v) in &ext.method_params {
                self.method_params
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
            for (k, v) in &ext.method_sigs {
                self.method_sigs
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
            for (k, v) in &ext.typed_methods {
                self.typed_methods
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
        }
        self.import_shapes(program);
    }

    fn is_flag_type(&self, t: &TypeExpr) -> bool {
        let TypeExpr::Named { path, .. } = t else {
            return false;
        };
        match path.as_slice() {
            [name] => self.any_types.contains(name),
            [module, name] => self
                .external_apis
                .get(module)
                .is_some_and(|api| api.any_types.contains(name)),
            _ => false,
        }
    }

    fn is_local_type_name(&self, name: &str) -> bool {
        !self.is_declared(name)
            && (self.structs.contains(name)
                || self.empty_structs.contains(name)
                || self.enums.contains(name)
                || self.any_types.contains(name)
                || self.newtypes.contains(name))
    }

    fn emit_line(&mut self, span: Span, text: &str) {
        let pad = "    ".repeat(self.indent);
        self.out.push_str(&pad);
        self.out.push_str(text);
        self.out.push('\n');
        self.source_map.record(self.rs_line, span);
        self.rs_line += 1 + text.matches('\n').count();
    }

    fn emit_raw_line(&mut self, text: &str) {
        let pad = "    ".repeat(self.indent);
        self.out.push_str(&pad);
        self.out.push_str(text);
        self.out.push('\n');
        self.rs_line += 1 + text.matches('\n').count();
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.read_only.push(HashSet::new());
        self.smart_casts.push(HashMap::new());
        self.borrowed_vars.push(HashSet::new());
        self.var_types.push(HashMap::new());
        self.var_modes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.read_only.pop();
        self.smart_casts.pop();
        self.borrowed_vars.pop();
        self.scopes.pop();
        self.var_types.pop();
        self.var_modes.pop();
    }

    fn is_declared(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|s| s.contains_key(name))
    }

    fn declare(&mut self, name: &str, ty: Option<TypeExpr>, mode: VarMode) {
        self.declare_typed(name, BindingType { ty, receiver: None }, mode);
    }

    fn declare_binding(&mut self, name: &str, ty: Option<TypeExpr>, value: &Expr, mode: VarMode) {
        // Resolve the initializer before inserting a possibly shadowing name.
        let mut source = value;
        while let Expr::Attach { expr, .. } = source {
            source = expr;
        }
        let receiver = match source {
            Expr::Ident(n, _) => self.binding_type(n).and_then(|b| b.receiver.clone()),
            Expr::Field { .. } => self.receiver_type(source),
            _ => None,
        };
        self.declare_typed(name, BindingType { ty, receiver }, mode);
    }

    fn declare_typed(&mut self, name: &str, binding: BindingType, mode: VarMode) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string(), false);
        }
        if let Some(vt) = self.var_types.last_mut() {
            vt.insert(name.to_string(), binding);
        }
        if let Some(vm) = self.var_modes.last_mut() {
            vm.insert(name.to_string(), mode);
        }
    }

    fn binding_type(&self, name: &str) -> Option<&BindingType> {
        self.var_types.iter().rev().find_map(|m| m.get(name))
    }

    fn lookup_var_type(&self, name: &str) -> Option<TypeExpr> {
        self.binding_type(name)?.ty.clone()
    }

    fn is_str_expr(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Str(_, _) => true,
            Expr::Attach { expr, .. } => self.is_str_expr(expr),
            Expr::Binary {
                op: BinaryOp::Add,
                left,
                right,
                ..
            } => self.is_str_expr(left) || self.is_str_expr(right),
            _ => matches!(
                self.infer_expr_type(expr),
                Some(TypeExpr::Named { path, .. }) if path.len() == 1 && path[0].eq_ignore_ascii_case("str")
            ),
        }
    }

    fn lookup_var_mode(&self, name: &str) -> VarMode {
        self.var_modes
            .iter()
            .rev()
            .find_map(|m| m.get(name).copied())
            .unwrap_or(VarMode::Owned)
    }

    fn is_borrowed_copy_var(&self, name: &str) -> bool {
        matches!(
            self.lookup_var_mode(name),
            VarMode::BorrowRead | VarMode::BorrowMut
        ) && self
            .lookup_var_type(name)
            .as_ref()
            .is_some_and(|t| self.is_copy_type_ctx(t))
    }

    fn lookup_struct_field_type(&self, obj_ty: &TypeExpr, field: &str) -> Option<TypeExpr> {
        let TypeExpr::Named { path, .. } = obj_ty else {
            return None;
        };
        if path.len() == 1 {
            if let Some(ty) = self
                .struct_fields
                .get(&path[0])
                .and_then(|fs| fs.get(field))
            {
                return Some(ty.clone());
            }
            for api in self.external_apis.values() {
                if let Some(ty) = api.struct_fields.get(&path[0]).and_then(|fs| fs.get(field)) {
                    return Some(ty.clone());
                }
            }
        } else if path.len() >= 2 {
            return ModuleApi::resolve_route(&self.external_apis, &path[0])
                .and_then(|api| api.struct_fields.get(&path[1]))
                .and_then(|fs| fs.get(field))
                .cloned();
        }
        None
    }

    // Shape field names are suitable for Rust construction, but a receiver
    // needs the declaring module at each step of a field chain.
    fn receiver_type(&self, object: &Expr) -> Option<TypeExpr> {
        if let Expr::Ident(name, _) = object
            && let Some(ty) = self.binding_type(name).and_then(|b| b.receiver.as_ref())
        {
            return Some(ty.clone());
        }
        if let Expr::Attach { expr, .. } = object {
            return self.receiver_type(expr);
        }
        let Expr::Field {
            object: parent,
            field,
            ..
        } = object
        else {
            return self.infer_expr_type(object);
        };
        let TypeExpr::Named { path, args, .. } = self.receiver_type(parent)? else {
            return None;
        };
        match path.as_slice() {
            [owner] => self.receiver_scope.field_type(None, owner, &args, field),
            [route, owner] => {
                self.receiver_scope
                    .dependency(route)?
                    .field_type(Some(route), owner, &args, field)
            }
            _ => None,
        }
    }

    fn indirect_receiver(&self, object: &Expr) -> Option<(&ModuleApi, String, String)> {
        let TypeExpr::Named { path, .. } = self.receiver_type(object)? else {
            return None;
        };
        let [route, owner] = path.as_slice() else {
            return None;
        };
        if self.external_apis.contains_key(route) {
            return None;
        }
        Some((
            self.receiver_scope.dependency(route)?,
            route.clone(),
            owner.clone(),
        ))
    }

    fn receiver_method(&self, object: &Expr, field: &str) -> Option<&MethodSig> {
        let TypeExpr::Named { path, .. } = self.infer_expr_type(object)? else {
            return None;
        };
        let key = (path.last()?.clone(), field.to_owned());
        if let [module, _] = path.as_slice()
            && let Some(api) = ModuleApi::resolve_route(&self.external_apis, module)
        {
            return api.typed_methods.get(&key);
        }
        self.typed_methods.get(&key)
    }

    fn lookup_call_return(&self, callee: &Expr) -> Option<ReturnType> {
        match callee {
            Expr::Ident(name, _) => self.fn_returns.get(name).cloned().flatten(),
            Expr::ModuleAccess { module, member, .. } => self
                .external_apis
                .get(module)
                .and_then(|api| api.fn_returns.get(member))
                .cloned()
                .flatten(),
            Expr::Field { object, field, .. } => {
                if let Some(idx) = self.witness_for(object, field) {
                    let req = &self.needs()[idx];
                    return req.result.clone().map(|ty| ReturnType {
                        span: ty.span(),
                        ty,
                        attach: req.result_borrow,
                    });
                }
                if let Some((api, route, owner)) = self.indirect_receiver(object) {
                    let key = (owner, field.clone());
                    let mut sig = api.typed_methods.get(&key)?.clone();
                    api.qualify_method_return(&route, &key, &mut sig);
                    return sig.ret;
                }
                if let Some(sig) = self.receiver_method(object, field) {
                    return sig.ret.clone();
                }
                self.method_sigs.get(field).and_then(|s| s.ret.clone())
            }
            _ => None,
        }
    }

    fn mark_borrowed(&mut self, name: &str) {
        if let Some(b) = self.borrowed_vars.last_mut() {
            b.insert(name.to_string());
        }
    }

    fn is_var_borrowed(&self, name: &str) -> bool {
        self.borrowed_vars.iter().rev().any(|b| b.contains(name))
    }

    fn add_smart_cast(&mut self, target: SmartCastTarget, inner_ty: TypeExpr) {
        if let Some(frame) = self.smart_casts.last_mut() {
            frame.insert(target, inner_ty);
        }
    }

    fn lookup_smart_cast(&self, target: &SmartCastTarget) -> Option<TypeExpr> {
        self.smart_casts
            .iter()
            .rev()
            .find_map(|f| f.get(target).cloned())
    }

    fn lookup_target_raw_type(&self, target: &SmartCastTarget) -> Option<TypeExpr> {
        let mut curr = self.lookup_var_type(&target.root)?;
        for f in &target.fields {
            curr = self.lookup_struct_field_type(&curr, f)?;
        }
        Some(curr)
    }

    fn is_behind_borrow(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Ident(n, _) => self.is_var_borrowed(n),
            Expr::Field { object, .. } => self.is_behind_borrow(object),
            Expr::Try { expr: inner, .. } => {
                if !self.is_behind_borrow(inner) {
                    return false;
                }
                match self.infer_expr_type(expr) {
                    Some(t) => !is_copy_type(&t),
                    None => true,
                }
            }
            _ => false,
        }
    }

    fn is_smart_cast_non_copy(&self, expr: &Expr) -> bool {
        if let Some(t) = SmartCastTarget::from_expr(expr)
            && let Some(inner) = self.lookup_smart_cast(&t)
        {
            return !is_copy_type(&inner);
        }
        false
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

    fn infer_if_expr_type(
        &self,
        branches: &[(Expr, Vec<Stmt>)],
        else_body: &[Stmt],
        span: Span,
    ) -> Option<TypeExpr> {
        let mut saw_none = false;
        let mut found: Option<TypeExpr> = None;
        let mut negated_none = Vec::new();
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
                span,
            }),
            (Some(t), _) => Some(t),
            _ => None,
        }
    }

    fn infer_expr_type(&self, expr: &Expr) -> Option<TypeExpr> {
        if let Some(target) = SmartCastTarget::from_expr(expr)
            && let Some(inner) = self.lookup_smart_cast(&target)
        {
            return Some(inner);
        }
        self.infer_expr_type_raw(expr)
    }

    fn infer_expr_type_raw(&self, expr: &Expr) -> Option<TypeExpr> {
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
            Expr::Format(..) | Expr::Str(_, _) => Some(TypeExpr::Named {
                path: vec!["Str".to_string()],
                args: vec![],
                span: sp,
            }),
            Expr::Bool(_, _) => Some(TypeExpr::Named {
                path: vec!["Bool".to_string()],
                args: vec![],
                span: sp,
            }),
            Expr::Ident(n, _) => self
                .lookup_var_type(n)
                .or_else(|| self.type_info.const_types.get(n).cloned())
                .or_else(|| {
                    (!self.is_declared(n) && self.empty_structs.contains(n)).then(|| {
                        TypeExpr::Named {
                            path: vec![n.clone()],
                            args: vec![],
                            span: sp,
                        }
                    })
                }),
            Expr::ModuleAccess { module, member, .. } => self
                .external_apis
                .get(module)
                .and_then(|api| api.type_info.const_types.get(member).cloned()),
            Expr::Field { object, field, .. } => {
                if let Expr::Ident(n, _) = object.as_ref()
                    && !self.is_declared(n)
                    && self.any_types.contains(n)
                {
                    return Some(TypeExpr::Named {
                        path: vec![n.clone()],
                        args: vec![],
                        span: sp,
                    });
                }
                let obj_ty = self.infer_expr_type(object)?;
                self.shapes
                    .get(&self.lower_type(&obj_ty))
                    .and_then(|shape| shape.field(field))
                    .map(|f| f.ty.clone())
                    .or_else(|| self.lookup_struct_field_type(&obj_ty, field))
            }
            Expr::Map(pairs, span) => {
                let (key, value) = pairs.first()?;
                Some(TypeExpr::Named {
                    path: vec!["Map".into()],
                    args: vec![self.infer_expr_type(key)?, self.infer_expr_type(value)?],
                    span: *span,
                })
            }
            Expr::List(items, _) => Some(TypeExpr::Named {
                path: vec!["List".into()],
                args: items
                    .first()
                    .and_then(|item| self.infer_expr_type(item))
                    .into_iter()
                    .collect(),
                span: sp,
            }),
            Expr::Index { object, index, .. } => {
                self.infer_expr_type(object)?.sequence_index_type(index, sp)
            }
            Expr::Object { head, .. } => self.constructor_type(head),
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
                UnaryOp::Not => Some(TypeExpr::Named {
                    path: vec!["bool".to_string()],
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
                | BinaryOp::And
                | BinaryOp::Or => Some(TypeExpr::Named {
                    path: vec!["bool".to_string()],
                    args: vec![],
                    span: sp,
                }),
                _ => self
                    .infer_expr_type(left)
                    .or_else(|| self.infer_expr_type(right)),
            },
            Expr::Try { expr, .. } => {
                let inner = self.infer_expr_type(expr)?;
                match inner {
                    TypeExpr::Optional { inner, .. } => Some(*inner),
                    TypeExpr::Named { path, args, .. }
                        if path.len() == 1 && path[0] == "Result" =>
                    {
                        args.into_iter().next()
                    }
                    _ => None,
                }
            }
            Expr::OrElse { expr, fallback, .. } => self
                .infer_expr_type(expr)
                .and_then(|t| match t {
                    TypeExpr::Optional { inner, .. } => Some(*inner),
                    TypeExpr::Named { path, args, .. }
                        if path.len() == 1 && path[0] == "Result" =>
                    {
                        args.into_iter().next()
                    }
                    _ => None,
                })
                .or_else(|| self.infer_expr_type(fallback)),
            Expr::If {
                branches,
                else_body,
                ..
            } => self.infer_if_expr_type(branches, else_body, sp),
            Expr::Call { callee, args, .. } => {
                if let Expr::Ident(name, _) = callee.as_ref() {
                    if name == "Some" && args.len() == 1 {
                        return self.infer_expr_type(&args[0].value).map(|inner| {
                            TypeExpr::Optional {
                                inner: Box::new(inner),
                                span: sp,
                            }
                        });
                    }
                    if name == "len" {
                        return Some(TypeExpr::Named {
                            path: vec!["int".to_string()],
                            args: vec![],
                            span: sp,
                        });
                    }
                    if self.structs.contains(name) || self.newtypes.contains(name) {
                        return Some(TypeExpr::Named {
                            path: vec![name.clone()],
                            args: vec![],
                            span: sp,
                        });
                    }
                }
                if let Some((m, item)) = callee.module_member()
                    && self.external_apis.get(m).is_some_and(|api| {
                        api.structs.contains(item) || api.readonly_newtypes.contains(item)
                    })
                {
                    return Some(TypeExpr::Named {
                        path: vec![m.to_string(), item.to_string()],
                        args: vec![],
                        span: sp,
                    });
                }
                let key = match callee.as_ref() {
                    Expr::ModuleAccess { module, member, .. } => {
                        Some(format!("{module}::{member}"))
                    }
                    // A Rust-facing name can identify an unrelated import.
                    // Indirect methods use the qualified signature below.
                    Expr::Field { object, field, .. }
                        if self.indirect_receiver(object).is_none() =>
                    {
                        self.infer_expr_type(object)
                            .map(|owner| format!("{}.{field}", self.lower_type(&owner)))
                    }
                    _ => None,
                };
                let ret = key
                    .and_then(|key| self.returns.get(&key).cloned())
                    .or_else(|| self.lookup_call_return(callee).map(|r| r.ty))?;
                if let Some(generics) = self.lookup_fn_generics(callee)
                    && !generics.is_empty()
                    && let Some(params) = self.lookup_fn_param_types(callee)
                {
                    return Some(crate::copyability::call_result(
                        &ret,
                        generics,
                        params.iter().map(Option::as_ref),
                        args,
                        |expr| self.infer_expr_type(expr),
                    ));
                }
                Some(ret)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.infer_match_expr_type(scrutinee.as_deref(), arms),
            Expr::ForeignBlock { ret, .. } => ret.clone(),
            _ => None,
        }
    }

    fn emit_program(&mut self, program: &Program) {
        let resolved = self.resolved_imports.clone();
        match self.emit_kind {
            EmitKind::Crate { is_lib } => {
                self.emit_raw_line(
                    "#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_parens, non_upper_case_globals)]",
                );
                self.emit_raw_line("extern crate phos_runtime;");
                self.emit_raw_line("use phos_runtime::prelude::PhosShow as _;");
                self.emit_raw_line("use phos_runtime::prelude::PhosOr as _;");

                let mut declared_crates: HashSet<ResolvedTarget> = HashSet::new();
                for imp in &resolved.modules {
                    if let (Some(krate), Some(hmod)) =
                        (imp.target.rust_crate_name(), imp.target.hmod_ident())
                        && declared_crates.insert(imp.target.clone())
                    {
                        self.emit_line(imp.span, &format!("extern crate {krate} as {hmod};"));
                    }
                }
                for fimp in &resolved.from_imports {
                    if let (Some(krate), Some(hmod)) =
                        (fimp.target.rust_crate_name(), fimp.target.hmod_ident())
                        && declared_crates.insert(fimp.target.clone())
                    {
                        self.emit_line(fimp.span, &format!("extern crate {krate} as {hmod};"));
                    }
                }

                for imp in &resolved.modules {
                    if let Some(hmod) = imp.target.hmod_ident() {
                        self.emit_line(imp.span, &format!("use {hmod} as {};", imp.local_name));
                    }
                }

                for fimp in &resolved.from_imports {
                    let vis = if is_lib && fimp.exported { "pub " } else { "" };
                    if let Some(hmod) = fimp.target.hmod_ident() {
                        for sym in &fimp.symbols {
                            if let Some(alias) = &sym.alias {
                                self.emit_line(
                                    sym.span,
                                    &format!("{vis}use {hmod}::{} as {alias};", sym.name),
                                );
                            } else {
                                self.emit_line(
                                    sym.span,
                                    &format!("{vis}use {hmod}::{};", sym.name),
                                );
                            }
                        }
                    }
                }
            }
            EmitKind::InlineModule => {
                self.emit_raw_line("use super::phos_runtime;");
                self.emit_raw_line("use phos_runtime::prelude::PhosShow as _;");
                self.emit_raw_line("use phos_runtime::prelude::PhosOr as _;");
                for imp in &resolved.modules {
                    if let Some(hmod) = imp.target.hmod_ident() {
                        self.emit_line(
                            imp.span,
                            &format!("use super::{hmod} as {};", imp.local_name),
                        );
                    }
                }
                for fimp in &resolved.from_imports {
                    let vis = if fimp.exported { "pub " } else { "" };
                    if let Some(hmod) = fimp.target.hmod_ident() {
                        for sym in &fimp.symbols {
                            if let Some(alias) = &sym.alias {
                                self.emit_line(
                                    sym.span,
                                    &format!("{vis}use super::{hmod}::{} as {alias};", sym.name),
                                );
                            } else {
                                self.emit_line(
                                    sym.span,
                                    &format!("{vis}use super::{hmod}::{};", sym.name),
                                );
                            }
                        }
                    }
                }
            }
            EmitKind::ProdEntry { is_lib } => {
                for imp in &resolved.modules {
                    if let Some(hmod) = imp.target.hmod_ident() {
                        let prefix = match &imp.target {
                            ResolvedTarget::Local(_) => "self::",
                            _ => "",
                        };
                        self.emit_line(
                            imp.span,
                            &format!("use {prefix}{hmod} as {};", imp.local_name),
                        );
                    }
                }
                for fimp in &resolved.from_imports {
                    let vis = if is_lib && fimp.exported { "pub " } else { "" };
                    if let Some(hmod) = fimp.target.hmod_ident() {
                        let prefix = match &fimp.target {
                            ResolvedTarget::Local(_) => "self::",
                            _ => "",
                        };
                        for sym in &fimp.symbols {
                            if let Some(alias) = &sym.alias {
                                self.emit_line(
                                    sym.span,
                                    &format!("{vis}use {prefix}{hmod}::{} as {alias};", sym.name),
                                );
                            } else {
                                self.emit_line(
                                    sym.span,
                                    &format!("{vis}use {prefix}{hmod}::{};", sym.name),
                                );
                            }
                        }
                    }
                }
            }
            EmitKind::StdSubmodule | EmitKind::StdRoot => {
                if matches!(self.emit_kind, EmitKind::StdSubmodule) {
                    self.emit_raw_line("use super::phos_runtime;");
                }
                self.emit_raw_line("use phos_runtime::prelude::PhosShow as _;");
                self.emit_raw_line("use phos_runtime::prelude::PhosOr as _;");
                let mut declared_std: HashSet<String> = HashSet::new();
                for imp in &resolved.modules {
                    if let ResolvedTarget::Std(pkg) = &imp.target
                        && declared_std.insert(pkg.clone())
                    {
                        self.emit_line(
                            imp.span,
                            &format!("extern crate phos_std_{pkg} as __hmod_std_{pkg};"),
                        );
                    }
                }
                for fimp in &resolved.from_imports {
                    if let ResolvedTarget::Std(pkg) = &fimp.target
                        && declared_std.insert(pkg.clone())
                    {
                        self.emit_line(
                            fimp.span,
                            &format!("extern crate phos_std_{pkg} as __hmod_std_{pkg};"),
                        );
                    }
                }
                for imp in &resolved.modules {
                    match &imp.target {
                        ResolvedTarget::Core => {}
                        ResolvedTarget::Std(pkg) => {
                            self.emit_line(
                                imp.span,
                                &format!("use __hmod_std_{pkg} as {};", imp.local_name),
                            );
                        }
                        ResolvedTarget::Local(sub) => {
                            self.emit_line(
                                imp.span,
                                &format!("use super::{sub} as {};", imp.local_name),
                            );
                        }
                    }
                }
                for fimp in &resolved.from_imports {
                    let vis = if fimp.exported { "pub " } else { "" };
                    let base = match &fimp.target {
                        ResolvedTarget::Core => continue,
                        ResolvedTarget::Std(pkg) => format!("__hmod_std_{pkg}"),
                        ResolvedTarget::Local(sub)
                            if matches!(self.emit_kind, EmitKind::StdRoot) =>
                        {
                            format!("self::{sub}")
                        }
                        ResolvedTarget::Local(sub) => format!("super::{sub}"),
                    };
                    for sym in &fimp.symbols {
                        if let Some(alias) = &sym.alias {
                            self.emit_line(
                                sym.span,
                                &format!("{vis}use {base}::{} as {alias};", sym.name),
                            );
                        } else {
                            self.emit_line(sym.span, &format!("{vis}use {base}::{};", sym.name));
                        }
                    }
                }
            }
        }
        for (name, methods) in &program.contracts {
            self.emit_line(methods[0].span, &format!("pub trait {name} {{"));
            for method in methods {
                let signature = self.render_fn_signature(method, false);
                self.emit_line(method.span, &format!("    {signature};"));
            }
            self.emit_line(methods[0].span, "}");
        }
        for imp in &program.imports {
            if imp.path.is_bare() {
                let module = imp.local_name();
                if let Some(api) = self.external_apis.get(module) {
                    let mut names: Vec<_> = api.units.declared_names().cloned().collect();
                    names.sort();
                    for name in names {
                        self.emit_line(imp.span, &format!("use {module}::{name};"));
                    }
                }
            }
        }
        self.emit_raw_line("");

        let local_types: HashSet<_> = program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::TypeAll(t) => Some(&t.name),
                Item::TypeOne(t) => Some(&t.name),
                Item::TypeNewtype(t) => Some(&t.name),
                Item::TypeAny(t) => Some(&t.name),
                Item::Unit(t) => Some(&t.name),
                _ => None,
            })
            .collect();
        let mut ext_traits: Vec<ExtensionTraitSpec> = vec![];
        let mut ext_fn_indices = HashSet::new();
        for (idx, item) in program.items.iter().enumerate() {
            if let Item::Fn(f) = item
                && let Some(path) = &f.receiver
                && (path.len() > 1 || !local_types.contains(&path[0]))
            {
                let target = path.join("::");
                ext_fn_indices.insert(idx);
                if let Some(spec) = ext_traits.iter_mut().find(|s| s.target_rust_path == target) {
                    spec.fn_indices.push(idx);
                } else {
                    ext_traits.push(ExtensionTraitSpec {
                        trait_name: format!("__PhosExt_{}_{}", self.module_prefix, path.join("_")),
                        target_rust_path: target,
                        fn_indices: vec![idx],
                    });
                }
            }
        }
        // Both forms bring extension traits into scope. Use the resolved Rust
        // module path so renamed imports and relative imports behave alike.
        let mut ext_sources = std::collections::BTreeSet::new();
        for target in resolved
            .modules
            .iter()
            .map(|i| &i.target)
            .chain(resolved.from_imports.iter().map(|i| &i.target))
        {
            if let ResolvedTarget::Local(id) = target {
                let module = match self.emit_kind {
                    EmitKind::InlineModule => format!("super::__hmod_local_{id}"),
                    EmitKind::StdSubmodule => format!("super::{id}"),
                    EmitKind::StdRoot => id.clone(),
                    _ => format!("__hmod_local_{id}"),
                };
                ext_sources.insert(module);
            }
        }
        for module in &ext_sources {
            self.emit_raw_line(&format!("use {module}::__phos_exts::*;"));
        }
        // Emit any `extern "./foo.rs"` modules referenced inside `def!rs` functions
        self.emit_rs_extern_modules(program);

        for (idx, item) in program.items.iter().enumerate() {
            match item {
                Item::Unit(u) => {
                    let name = &u.name;
                    let repr = &u.repr;
                    let derive = if self.can_derive_clone(name) {
                        "#[derive(Copy, Clone, PartialEq, PartialOrd, Debug)]"
                    } else {
                        "#[derive(PartialEq, PartialOrd, Debug)]"
                    };
                    self.emit_line(u.span, derive);
                    self.emit_line(u.span, "#[repr(transparent)]");
                    self.emit_line(u.span, &format!("pub struct {name}(pub {repr});"));
                    self.emit_line(u.span,&format!("impl phos_runtime::prelude::PhosShow for {name} {{ fn phos_show(&self) -> String {{ self.0.to_string() }} }}"));
                }
                Item::Const(c) => self.emit_const(c),
                Item::Alias(n, t) => {
                    self.emit_raw_line(&format!("pub type {n} = {};", self.lower_type(t)))
                }
                Item::TypeAll(s) => self.emit_type_all(s),
                Item::TypeOne(e) => self.emit_type_one(e, program),
                Item::TypeAny(a) => self.emit_type_any(a),
                Item::TypeNewtype(n) => self.emit_type_newtype(n),
                Item::Fn(f) => {
                    if ext_fn_indices.contains(&idx) {
                        continue;
                    }
                    self.emit_top_fn(f);
                }
            }
            self.emit_raw_line("");
        }

        // Emit module-scoped extension traits for foreign types
        for spec in &ext_traits {
            self.emit_extension_trait(spec, program);
            self.emit_raw_line("");
        }

        // Emit transitive extension export module (`__phos_exts`) for library / inline modules
        if matches!(
            self.emit_kind,
            EmitKind::Crate { is_lib: true }
                | EmitKind::ProdEntry { is_lib: true }
                | EmitKind::InlineModule
                | EmitKind::StdRoot
                | EmitKind::StdSubmodule
        ) {
            self.emit_raw_line("pub mod __phos_exts {");
            self.indent += 1;
            for spec in &ext_traits {
                self.emit_raw_line(&format!("pub use super::{};", spec.trait_name));
            }
            for module in &ext_sources {
                self.emit_raw_line(&format!("pub use super::{module}::__phos_exts::*;"));
            }
            self.indent -= 1;
            self.emit_raw_line("}");
        }
    }

    fn emit_rs_extern_modules(&mut self, program: &Program) {
        let mut rs_files: Vec<(String, Span)> = Vec::new();
        for item in &program.items {
            if let Item::Fn(f) = item
                && f.foreign == Some(ForeignLang::Rust)
            {
                collect_rs_externs(&f.body, &mut rs_files);
            }
        }
        for (rel, span) in rs_files {
            let full = self.base_dir.join(&rel);
            let abs = fs_canonical_or_join(&full);
            let mod_name = Path::new(&rel)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("rs_ext")
                .replace('-', "_");
            if self.emitted_rs_externs.insert(mod_name.clone()) {
                self.emit_line(span, &format!("#[path = {:?}]", abs.display().to_string()));
                self.emit_line(span, &format!("mod {mod_name};"));
            }
        }
    }

    fn emit_type_all(&mut self, s: &TypeAllDecl) {
        let gen_params = format_generics(&s.generics);
        let prelude = self.prelude_path();

        if s.is_empty {
            let derive = if self.can_derive_clone(&s.name) {
                "#[derive(Debug, Clone, Copy, PartialEq, Eq)]"
            } else {
                "#[derive(Debug, PartialEq, Eq)]"
            };
            self.emit_line(s.span, derive);
            self.emit_line(s.span, &format!("pub struct {}{gen_params};", s.name));
            self.emit_line(
                s.span,
                &format!(
                    "impl {prelude}::PhosShow for {} {{ fn phos_show(&self) -> String {{ {:?}.to_string() }} }}",
                    s.name, s.name
                ),
            );
            return;
        }

        let derive = self.data_derive(&s.name);
        self.emit_line(s.span, derive);
        self.emit_line(s.span, &format!("pub struct {}{gen_params} {{", s.name));
        self.indent += 1;
        for f in &s.fields {
            self.emit_line(
                f.span,
                &format!("pub {}: {},", f.name, self.lower_type(&f.ty)),
            );
        }
        self.indent -= 1;
        self.emit_line(s.span, "}");

        let impl_gen = if s.generics.is_empty() {
            String::new()
        } else {
            let bounds: Vec<String> = s
                .generics
                .iter()
                .map(|g| format!("{g}: std::fmt::Debug"))
                .collect();
            format!("<{}>", bounds.join(", "))
        };
        self.emit_line(
            s.span,
            &format!(
                "impl{impl_gen} {prelude}::PhosShow for {}{gen_params} {{ fn phos_show(&self) -> String {{ format!(\"{{self:?}}\") }} }}",
                s.name
            ),
        );
        self.emit_line(
            s.span,
            &format!(
                "impl{impl_gen} {prelude}::PhosErrorValue for {}{gen_params} {{ fn phos_err_message(&self) -> String {{ format!(\"{{self:?}}\") }} }}",
                s.name
            ),
        );
        if s.fields.iter().any(|f| f.default.is_some()) {
            self.emit_line(
                s.span,
                &format!("impl{gen_params} {}{gen_params} {{", s.name),
            );
            self.indent += 1;
            for f in &s.fields {
                if let Some(value) = &f.default {
                    let rhs = self.field_value(f, value);
                    self.emit_line(
                        f.span,
                        &format!(
                            "pub fn __hl_default_{}() -> {} {{ {rhs} }}",
                            f.name,
                            self.lower_type(&f.ty)
                        ),
                    );
                }
            }
            self.indent -= 1;
            self.emit_line(s.span, "}");
        }
    }

    fn emit_type_one(&mut self, e: &TypeOneDecl, program: &Program) {
        let gen_params = format_generics(&e.generics);
        let prelude = self.prelude_path();
        let from_edges =
            match resolve_enum_from_edges(e, program, &self.external_apis, &self.hl_file) {
                Ok(edges) => edges,
                Err(error) => {
                    self.error.get_or_insert(error);
                    return;
                }
            };

        let derive = self.data_derive(&e.name);
        self.emit_line(e.span, derive);
        self.emit_line(e.span, &format!("pub enum {}{gen_params} {{", e.name));
        self.indent += 1;
        for v in &e.variants {
            if v.fields.is_empty() {
                self.emit_line(v.span, &format!("{},", v.name));
            } else {
                let tys: Vec<String> = v.fields.iter().map(|f| self.lower_type(&f.ty)).collect();
                self.emit_line(v.span, &format!("{}({}),", v.name, tys.join(", ")));
            }
        }
        for edge in &from_edges {
            if edge.via_direct_ty.is_none() {
                self.emit_line(
                    edge.span,
                    &format!(
                        "{}({}),",
                        edge.direct_variant,
                        self.lower_type(&edge.target_ty)
                    ),
                );
            }
        }
        self.indent -= 1;
        self.emit_line(e.span, "}");

        let impl_gen = if e.generics.is_empty() {
            String::new()
        } else {
            let bounds: Vec<String> = e
                .generics
                .iter()
                .map(|g| format!("{g}: std::fmt::Debug"))
                .collect();
            format!("<{}>", bounds.join(", "))
        };
        self.emit_line(
            e.span,
            &format!(
                "impl{impl_gen} {prelude}::PhosShow for {}{gen_params} {{ fn phos_show(&self) -> String {{ format!(\"{{self:?}}\") }} }}",
                e.name
            ),
        );
        self.emit_line(
            e.span,
            &format!(
                "impl{impl_gen} {prelude}::PhosErrorValue for {}{gen_params} {{ fn phos_err_message(&self) -> String {{ format!(\"{{self:?}}\") }} }}",
                e.name
            ),
        );

        for edge in &from_edges {
            let target_rs = self.lower_type(&edge.target_ty);
            let body = match &edge.via_direct_ty {
                None => format!("{}::{}(err)", e.name, edge.direct_variant),
                Some(direct_ty) => {
                    let direct_rs = self.lower_type(direct_ty);
                    format!(
                        "{}::{}({direct_rs}::from(err))",
                        e.name, edge.direct_variant
                    )
                }
            };
            self.emit_line(
                edge.span,
                &format!(
                    "impl{gen_params} From<{target_rs}> for {}{gen_params} {{ fn from(err: {target_rs}) -> Self {{ {body} }} }}",
                    e.name
                ),
            );
        }
    }

    fn emit_type_any(&mut self, a: &TypeAnyDecl) {
        let prelude = self.prelude_path();
        let name = &a.name;
        let derive = if self.can_derive_clone(name) {
            "#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]"
        } else {
            "#[derive(PartialEq, Eq, Debug, Default)]"
        };
        self.emit_line(a.span, derive);
        self.emit_line(a.span, &format!("pub struct {name}(pub u64);"));
        self.emit_line(a.span, &format!("impl {name} {{"));
        self.indent += 1;
        for (idx, fl) in a.flags.iter().enumerate() {
            self.emit_line(
                fl.span,
                &format!("pub const {}: Self = Self(1u64 << {idx});", fl.name),
            );
        }
        for pr in &a.presets {
            let rhs = lower_any_preset_expr(&pr.expr);
            self.emit_line(
                pr.span,
                &format!("pub const {}: Self = Self({rhs});", pr.name),
            );
        }
        self.indent -= 1;
        self.emit_line(a.span, "}");

        // Bitmask operators: +, +=, -, -= (and ref combinations so &self works smoothly)
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::Add for {name} {{ type Output = Self; fn add(self, rhs: Self) -> Self {{ Self(self.0 | rhs.0) }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::Add<{name}> for &{name} {{ type Output = {name}; fn add(self, rhs: {name}) -> {name} {{ {name}(self.0 | rhs.0) }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::Add<&{name}> for {name} {{ type Output = {name}; fn add(self, rhs: &{name}) -> {name} {{ {name}(self.0 | rhs.0) }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::Add<&{name}> for &{name} {{ type Output = {name}; fn add(self, rhs: &{name}) -> {name} {{ {name}(self.0 | rhs.0) }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::AddAssign for {name} {{ fn add_assign(&mut self, rhs: Self) {{ self.0 |= rhs.0; }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::Sub for {name} {{ type Output = Self; fn sub(self, rhs: Self) -> Self {{ Self(self.0 & !rhs.0) }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::Sub<{name}> for &{name} {{ type Output = {name}; fn sub(self, rhs: {name}) -> {name} {{ {name}(self.0 & !rhs.0) }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::Sub<&{name}> for {name} {{ type Output = {name}; fn sub(self, rhs: &{name}) -> {name} {{ {name}(self.0 & !rhs.0) }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::Sub<&{name}> for &{name} {{ type Output = {name}; fn sub(self, rhs: &{name}) -> {name} {{ {name}(self.0 & !rhs.0) }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl std::ops::SubAssign for {name} {{ fn sub_assign(&mut self, rhs: Self) {{ self.0 &= !rhs.0; }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl {prelude}::PhosContains<{name}> for {name} {{ fn phos_in(&self, item: &{name}) -> bool {{ (self.0 & item.0) == item.0 }} }}"
            ),
        );
        self.emit_line(
            a.span,
            &format!(
                "impl {prelude}::PhosShow for {name} {{ fn phos_show(&self) -> String {{ format!(\"{{self:?}}\") }} }}"
            ),
        );
    }

    fn emit_type_newtype(&mut self, n: &TypeNewtypeDecl) {
        let prelude = self.prelude_path();
        let can_clone = self.can_derive_clone(&n.name);
        let is_copy = can_clone && is_type_copy(&n.base, &self.type_info, &self.dep_type_infos);
        let is_float = is_type_float(&n.base, &self.type_info, &self.dep_type_infos);
        let base_ty = self.lower_type(&n.base);
        if n.where_clause.is_some() {
            let derive = if !self.can_derive_equality(&n.name) {
                if is_copy {
                    "#[derive(Clone, Copy)]"
                } else if can_clone {
                    "#[derive(Clone)]"
                } else {
                    ""
                }
            } else if !can_clone {
                "#[derive(PartialEq)]"
            } else if is_copy && !is_float {
                "#[derive(Clone, Copy, PartialEq, Eq)]"
            } else if is_copy {
                "#[derive(Clone, Copy, PartialEq)]"
            } else {
                "#[derive(Clone, PartialEq)]"
            };
            // Keep storage private even to code generated in the enclosing module.
            let mod_ident = format!("__hl_nt_{}", n.name);
            self.emit_line(n.span, "#[allow(non_snake_case)]");
            self.emit_line(n.span, &format!("mod {mod_ident} {{"));
            self.indent += 1;
            self.emit_line(n.span, "use super::*;");
            self.emit_line(n.span, "#[repr(transparent)]");
            self.emit_line(n.span, derive);
            self.emit_line(
                n.span,
                &format!(
                    "pub struct {}({prelude}::ReadOnlyValue<{base_ty}>);",
                    n.name
                ),
            );
            self.emit_line(
                n.span,
                &format!(
                    "impl {} {{ #[inline(always)] pub fn {REFINED_NEWTYPE_CTOR}(value: {base_ty}) -> Self {{ Self({prelude}::ReadOnlyValue {{ value }}) }} }}",
                    n.name
                ),
            );
            self.emit_line(
                n.span,
                &format!(
                    "impl std::ops::Deref for {} {{ type Target = {prelude}::ReadOnlyValue<{base_ty}>; #[inline(always)] fn deref(&self) -> &Self::Target {{ &self.0 }} }}",
                    n.name
                ),
            );
            self.emit_line(
                n.span,
                &format!(
                    "impl std::fmt::Debug for {} {{ fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{ f.debug_struct({:?}).field(\"value\", &self.0.value).finish() }} }}",
                    n.name, n.name
                ),
            );
            self.indent -= 1;
            self.emit_line(n.span, "}");
            self.emit_line(n.span, &format!("pub use {mod_ident}::{};", n.name));
        } else {
            let derive = if !self.can_derive_equality(&n.name) {
                if is_copy {
                    "#[derive(Debug, Clone, Copy)]"
                } else {
                    self.data_derive(&n.name)
                }
            } else if !can_clone {
                "#[derive(Debug, PartialEq)]"
            } else if is_copy && !is_float {
                "#[derive(Debug, Clone, Copy, PartialEq, Eq)]"
            } else if is_copy {
                "#[derive(Debug, Clone, Copy, PartialEq)]"
            } else {
                "#[derive(Debug, Clone, PartialEq)]"
            };
            self.emit_line(n.span, derive);
            self.emit_line(
                n.span,
                &format!("pub struct {} {{ pub value: {base_ty} }}", n.name),
            );
        }
        self.emit_line(
            n.span,
            &format!(
                "impl {prelude}::PhosShow for {} {{ fn phos_show(&self) -> String {{ format!(\"{{self:?}}\") }} }}",
                n.name
            ),
        );
    }

    fn emit_extension_trait(&mut self, spec: &ExtensionTraitSpec, program: &Program) {
        self.emit_raw_line(&format!("pub trait {} {{", spec.trait_name));
        self.indent += 1;
        for &idx in &spec.fn_indices {
            if let Item::Fn(f) = &program.items[idx] {
                let sig = self.render_fn_signature(f, false);
                self.emit_line(f.span, &format!("{sig};"));
            }
        }
        self.indent -= 1;
        self.emit_raw_line("}");

        self.emit_raw_line(&format!(
            "impl {} for {} {{",
            spec.trait_name, spec.target_rust_path
        ));
        self.indent += 1;
        for &idx in &spec.fn_indices {
            if let Item::Fn(f) = &program.items[idx] {
                self.emit_fn(f, false);
            }
        }
        self.indent -= 1;
        self.emit_raw_line("}");
    }

    // Delegate cleanup to Rust so all exits (including task errors and early
    // returns) obey the same ownership and destruction rules.
    fn emit_drop(&mut self, ty: &str, generics: &str, methods: &[FnDecl]) {
        if let Some(hook) = methods.iter().find(|f| f.name == "__before_free__") {
            self.emit_line(
                hook.span,
                &format!("impl{generics} Drop for {ty}{generics} {{ fn drop(&mut self) {{ self.__before_free__(); }} }}"),
            );
        }
    }

    fn emit_top_fn(&mut self, f: &FnDecl) {
        if let Some(recv) = &f.receiver {
            let recv_path = recv.join("::");
            let generics = self
                .struct_generics
                .get(&recv_path)
                .map_or_else(String::new, |g| format_generics(g));
            self.emit_line(f.span, &format!("impl{generics} {recv_path}{generics} {{"));
            self.indent += 1;
            self.emit_fn(f, true);
            self.indent -= 1;
            self.emit_line(f.span, "}");
            self.emit_drop(&recv_path, &generics, std::slice::from_ref(f));
        } else {
            self.emit_fn(f, true);
        }
    }

    fn lower_return_type(
        &self,
        ty: &TypeExpr,
        attach: Option<AttachKind>,
        lifetime: &str,
    ) -> String {
        let base = self.lower_type(ty);
        match attach {
            Some(AttachKind::Read) => format!("&{lifetime}{base}"),
            Some(AttachKind::Mut) => format!("&{lifetime}mut {base}"),
            _ => base,
        }
    }

    fn render_fn_signature(&self, f: &FnDecl, allow_pub: bool) -> String {
        let mut params = Vec::new();
        for p in &f.params {
            if p.is_self {
                let s = match p.attach {
                    Some(AttachKind::Mut) => "&mut self",
                    Some(AttachKind::Take) if allow_pub => "mut self",
                    Some(AttachKind::Take) => "self",
                    _ => "&self",
                };
                params.push(s.to_string());
            } else {
                let ty = p.ty.as_ref().unwrap();
                let base = self.lower_type(ty);
                let full = if matches!(ty, TypeExpr::FnType { .. }) {
                    base
                } else {
                    match param_pass_mode_ctx(p, &self.type_info, &self.dep_type_infos) {
                        ParamPass::Value | ParamPass::OwnedMove => base,
                        ParamPass::BorrowRead => self.read_type(ty),
                        ParamPass::BorrowMut => format!("&mut {base}"),
                    }
                };
                let binding = if allow_pub
                    && matches!(
                        param_pass_mode_ctx(p, &self.type_info, &self.dep_type_infos),
                        ParamPass::Value | ParamPass::OwnedMove
                    ) {
                    "mut "
                } else {
                    ""
                };
                params.push(format!("{binding}{}: {full}", p.name));
            }
        }
        let ret_part = match &f.ret {
            Some(r) => {
                let full = self.lower_return_type(&r.ty, r.attach, "");
                format!(" -> {full}")
            }
            None => String::new(),
        };
        let vis = if !allow_pub || (f.name == "main" && f.receiver.is_none()) {
            ""
        } else {
            "pub "
        };
        let gen_params = self.structural_signature(f, &mut params);
        format!(
            "{vis}fn {}{gen_params}({}){ret_part}",
            f.name,
            params.join(", ")
        )
    }

    fn emit_fn(&mut self, f: &FnDecl, allow_pub: bool) {
        self.push_scope();
        self.current_owner_type = f.receiver.as_ref().and_then(|v| v.last().cloned());
        self.current_enum = self
            .current_owner_type
            .clone()
            .filter(|n| self.enums.contains(n));
        for p in &f.params {
            let ty = if p.is_self {
                f.receiver.clone().map(|path| TypeExpr::Named {
                    path,
                    args: vec![],
                    span: p.span,
                })
            } else {
                p.ty.clone()
            };
            let mode = match param_pass_mode_ctx(p, &self.type_info, &self.dep_type_infos) {
                ParamPass::BorrowRead => VarMode::BorrowRead,
                ParamPass::BorrowMut => VarMode::BorrowMut,
                _ => VarMode::Owned,
            };
            self.declare(&p.name, ty, mode);
            if mode != VarMode::Owned {
                self.mark_borrowed(&p.name);
            }
            if mode == VarMode::BorrowRead {
                self.read_only.last_mut().unwrap().insert(p.name.clone());
            }
        }
        self.current_fn_name = f.name.clone();
        self.current_timed_test = false;
        self.current_fn_ret = f.ret.clone();
        let result = f.ret.as_ref().and_then(|r| is_result_type(&r.ty));
        self.current_fn_returns_result = result.is_some();
        self.current_fn_returns_unit_result = result.is_some_and(|(ok, _)| is_none_type(ok));
        let is_result_main =
            self.current_fn_returns_result && f.name == "main" && f.receiver.is_none();
        let mut sig = self.render_fn_signature(f, allow_pub);
        if is_result_main {
            sig = sig.replacen("fn main(", "fn __phos_main(", 1);
        }
        self.emit_line(f.span, &format!("{sig} {{"));
        self.indent += 1;
        self.emit_function_body(f);
        self.indent -= 1;
        self.emit_line(f.span, "}");
        self.pop_scope();
        if is_result_main {
            self.emit_line(f.span, "fn main() {");
            self.indent += 1;
            self.emit_line(f.span, "if let Err(__phos_err) = __phos_main() {");
            self.indent += 1;
            self.emit_line(
                f.span,
                "eprintln!(\"Fehler: {}\", (&__phos_err).phos_show());",
            );
            self.emit_line(f.span, "std::process::exit(1);");
            self.indent -= 1;
            self.emit_line(f.span, "}");
            self.indent -= 1;
            self.emit_line(f.span, "}");
        }
    }
    fn is_local_str_const(&self, name: &str) -> bool {
        self.type_info
            .const_types
            .get(name)
            .is_some_and(is_str_type)
    }

    fn is_external_str_const(&self, module: &str, member: &str) -> bool {
        self.external_apis
            .get(module)
            .and_then(|api| api.type_info.const_types.get(member))
            .is_some_and(is_str_type)
    }

    fn emit_const(&mut self, c: &ConstDecl) {
        let ty = self
            .type_info
            .const_types
            .get(&c.name)
            .cloned()
            .or_else(|| c.ty.clone())
            .unwrap_or_else(|| TypeExpr::Named {
                path: vec!["int".to_string()],
                args: vec![],
                span: c.span,
            });
        if is_str_type(&ty) {
            let rhs = if let Some(folded) = self.local_const_str_values.get(&c.name) {
                format!("{folded:?}")
            } else {
                self.lower_const_expr(&c.value)
            };
            self.emit_line(c.span, &format!("pub const {}: &str = {rhs};", c.name));
        } else {
            let rust_ty = self.lower_type(&ty);
            let rhs = self.lower_const_expr(&c.value);
            self.emit_line(c.span, &format!("pub const {}: {rust_ty} = {rhs};", c.name));
        }
    }

    fn lower_wide_literal(&self, literal: &WideLiteral) -> String {
        if let WideLiteral::Fraction {
            negative,
            numerator,
            denominator,
        } = literal
        {
            return format!(
                "{}::Rational::from_words({negative}, &{numerator:?}, &{denominator:?})",
                self.prelude_path()
            );
        }
        let WideLiteral::Checked {
            kind,
            negative,
            magnitude,
        } = literal
        else {
            return "compile_error!(\"Breites Literal ohne Typ\")".into();
        };
        if *kind == WideNumberKind::BigInt {
            return format!(
                "{}::BigInt::from_words({negative}, &{magnitude:?})",
                self.prelude_path()
            );
        }
        let sign = if kind.signed() {
            format!("{negative}, ")
        } else {
            String::new()
        };
        format!(
            "{}::{}::from_words({sign}{magnitude:?})",
            self.prelude_path(),
            kind.name()
        )
    }

    fn lower_const_expr(&self, expr: &Expr) -> String {
        match expr {
            Expr::WideNumber(literal, _) => self.lower_wide_literal(literal),
            Expr::Int(v, _) => v.to_string(),
            Expr::Float(v, _) => {
                let s = format!("{v}");
                if s.contains('.') { s } else { format!("{s}.0") }
            }
            Expr::Str(s, _) => format!("{s:?}"),
            Expr::Bool(b, _) => b.to_string(),
            Expr::Ident(n, _) => n.clone(),
            Expr::ModuleAccess { module, member, .. } => format!("{module}::{member}"),
            Expr::Unary { op, expr, .. } => {
                let op_s = match op {
                    UnaryOp::Neg => "-",
                    UnaryOp::Not => "!",
                };
                format!("({op_s}{})", self.lower_const_expr(expr))
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                let op_s = match op {
                    BinaryOp::Add => "+",
                    BinaryOp::Sub => "-",
                    BinaryOp::Mul => "*",
                    BinaryOp::Div | BinaryOp::FloorDiv => "/",
                    BinaryOp::BitAnd => "&",
                    BinaryOp::BitOr => "|",
                    BinaryOp::BitXor => "^",
                    BinaryOp::Shl => "<<",
                    BinaryOp::Shr => ">>",
                    BinaryOp::In | BinaryOp::NotIn => unreachable!("non-constant membership"),
                    BinaryOp::Rem => "%",
                    BinaryOp::Eq => "==",
                    BinaryOp::Ne => "!=",
                    BinaryOp::Lt => "<",
                    BinaryOp::Le => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Ge => ">=",
                    BinaryOp::And => "&&",
                    BinaryOp::Or => "||",
                };
                format!(
                    "({} {op_s} {})",
                    self.lower_const_expr(left),
                    self.lower_const_expr(right)
                )
            }
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                let mut out = String::new();
                for (idx, (cond, body)) in branches.iter().enumerate() {
                    let kw = if idx == 0 { "if" } else { " else if" };
                    let val = match body.last() {
                        Some(Stmt::Expr { expr, .. }) => self.lower_const_expr(expr),
                        _ => "0".to_string(),
                    };
                    out.push_str(&format!("{kw} {} {{ {val} }}", self.lower_const_expr(cond)));
                }
                let eval = match else_body.last() {
                    Some(Stmt::Expr { expr, .. }) => self.lower_const_expr(expr),
                    _ => "0".to_string(),
                };
                out.push_str(&format!(" else {{ {eval} }}"));
                out
            }
            _ => "0".to_string(),
        }
    }

    fn emit_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::With { name, body, span } => {
                let result = self.lower_with(name, body, *span);
                let code = self.object_result(result);
                self.emit_line(*span, &code);
            }
            Stmt::Extern { path, dynamic, .. } => {
                if *dynamic {
                    if !self.c_unit.dynamic_libs.contains(path) {
                        self.c_unit.dynamic_libs.push(path.clone());
                    }
                } else if path.ends_with(".h") {
                    let inc = if path.starts_with("./") || path.starts_with("../") {
                        format!("#include {path:?}")
                    } else {
                        format!("#include <{path}>")
                    };
                    if !self.c_unit.includes.contains(&inc) {
                        self.c_unit.includes.push(inc);
                    }
                } else if path.ends_with(".c") {
                    if !self.c_unit.c_files.contains(path) {
                        self.c_unit.c_files.push(path.clone());
                    }
                } else if path.ends_with(".a") && !self.c_unit.static_archives.contains(path) {
                    self.c_unit.static_archives.push(path.clone());
                }
            }
            Stmt::Bind {
                name,
                ty,
                value,
                span,
                ..
            } => {
                let inferred_raw = self.infer_expr_type(value);
                let inferred = ty.clone().or_else(|| inferred_raw.clone());
                let rhs_borrowed = self.is_expr_borrowed_ref(value);
                if let Expr::OrMatch {
                    expr,
                    err_name,
                    arms,
                    span: om_span,
                } = value
                {
                    let prefix = match ty {
                        Some(t) => format!("let {name}: {} = ", self.lower_type(t)),
                        None => format!("let {name} = "),
                    };
                    self.emit_or_match_stmt(
                        expr,
                        err_name.as_deref(),
                        arms,
                        *om_span,
                        &prefix,
                        ";",
                    );
                    self.declare_binding(name, inferred, value, VarMode::Owned);
                    if rhs_borrowed {
                        self.mark_borrowed(name);
                    }
                    return;
                }
                let needs_opt_wrap = ty.as_ref().and_then(is_optional_type).is_some()
                    && !is_nested_optional(ty.as_ref().unwrap())
                    && !is_none_literal(value)
                    && !is_explicit_some(value)
                    && !inferred_raw
                        .as_ref()
                        .is_some_and(|t| is_optional_type(t).is_some());
                let (rhs, mode) = if let Expr::OrElse {
                    expr,
                    fallback,
                    span: oe_span,
                } = value
                    && !needs_opt_wrap
                {
                    self.lower_or_else_for_binding(expr, fallback, *oe_span, false)
                } else if ty.as_ref().and_then(is_optional_type).is_some()
                    || SmartCastTarget::from_expr(value)
                        .is_some_and(|t| self.lookup_smart_cast(&t).is_some())
                    || matches!(value,Expr::Ident(n,_) if !self.is_declared(n))
                {
                    (
                        self.lower_expr_for_expected(value, ty.as_ref()),
                        VarMode::Owned,
                    )
                } else {
                    self.lower_binding_rhs(value, inferred.as_ref())
                };
                self.declare_binding(name, inferred, value, mode);
                if mode == VarMode::BorrowRead {
                    self.read_only.last_mut().unwrap().insert(name.clone());
                }
                if rhs_borrowed || mode != VarMode::Owned {
                    self.mark_borrowed(name);
                }
                let mut_kw = if name == "_" || crate::checker::is_const_name(name) {
                    ""
                } else {
                    "mut "
                };
                if let Some(t) = ty {
                    self.emit_line(
                        *span,
                        &format!(
                            "let {mut_kw}{name}: {} = {rhs};",
                            match mode {
                                VarMode::BorrowRead => self.read_type(t),
                                VarMode::BorrowMut => format!("&mut {}", self.lower_type(t)),
                                VarMode::Owned => self.lower_type(t),
                            }
                        ),
                    );
                } else {
                    self.emit_line(*span, &format!("let {mut_kw}{name} = {rhs};"));
                }
            }
            Stmt::Assign {
                target,
                ty,
                value,
                span,
            } => {
                if let Expr::Ident(n, name_span) = target
                    && !self.is_declared(n)
                {
                    self.emit_stmt(&Stmt::Bind {
                        name: n.clone(),
                        name_span: *name_span,
                        ty: ty.clone(),
                        value: value.clone(),
                        span: *span,
                    });
                    return;
                }
                let lhs = match target {
                    Expr::Ident(n, _) if self.lookup_var_mode(n) == VarMode::BorrowMut => {
                        format!("*{n}")
                    }
                    _ => self.lower_lvalue(target),
                };
                let expected = self.infer_expr_type_raw(target);
                let rhs = if matches!(target, Expr::Ident(n,_) if self.lookup_var_mode(n)==VarMode::BorrowRead)
                {
                    self.lower_binding_rhs(value, expected.as_ref()).0
                } else {
                    self.lower_expr_for_expected(value, expected.as_ref())
                };
                self.emit_line(*span, &format!("{lhs} = {rhs};"));
            }
            Stmt::CompoundAssign {
                target,
                op,
                value,
                span,
            } => {
                let lhs = if let Expr::Ident(name, _) = target
                    && self.lookup_var_mode(name) == VarMode::BorrowMut
                    && self
                        .lookup_var_type(name)
                        .as_ref()
                        .is_some_and(is_copy_type)
                {
                    format!("*{name}")
                } else {
                    self.lower_expr(target)
                };
                if let Some(kind) = self
                    .infer_expr_type(target)
                    .as_ref()
                    .and_then(WideNumberKind::from_type)
                    && (*op != CompoundOp::Div || kind.fractional())
                {
                    let method = match op {
                        CompoundOp::Add => "add_checked",
                        CompoundOp::Sub => "sub_checked",
                        CompoundOp::Mul => "mul_checked",
                        CompoundOp::Div => "divide_checked",
                    };
                    let arg = self.lower_call_arg(value, Some(ParamPass::BorrowRead));
                    let place = match target {
                        Expr::Ident(n, _) if self.lookup_var_mode(n) == VarMode::BorrowMut => {
                            format!("*{n}")
                        }
                        _ => self.lower_lvalue(target),
                    };
                    // Evaluate the RHS before borrowing the destination (also for x += x).
                    let update = if kind == WideNumberKind::BigInt
                        && matches!(op, CompoundOp::Add | CompoundOp::Sub)
                    {
                        format!(
                            "__hl_slot.accumulate(&__hl_rhs, {});",
                            *op == CompoundOp::Sub
                        )
                    } else {
                        format!(
                            "*__hl_slot = {}::{}::{method}(__hl_slot, &__hl_rhs);",
                            self.prelude_path(),
                            kind.name()
                        )
                    };
                    self.emit_line(*span, &format!("{{ let __hl_rhs = (*({arg})).clone(); let __hl_slot = &mut {place}; {update} }}"));
                    return;
                }
                let rhs = self.lower_expr(value);
                if self
                    .infer_expr_type(target)
                    .is_some_and(|t| self.is_flag_type(&t))
                {
                    let sign = if *op == CompoundOp::Add { "+=" } else { "-=" };
                    self.emit_line(*span, &format!("{lhs} {sign} {rhs};"));
                    return;
                }
                let prelude = self.prelude_path();
                let rhs = if *op == CompoundOp::Div {
                    format!("({rhs}) as f64")
                } else {
                    rhs
                };
                let operation = match op {
                    CompoundOp::Add => "Arithmetic::add",
                    CompoundOp::Sub => "Arithmetic::sub",
                    CompoundOp::Mul => "Arithmetic::mul",
                    CompoundOp::Div => "divide",
                };
                self.emit_line(*span,&format!(
 "{{ let __hl_rhs = {rhs}; let __hl_slot = &mut {lhs}; *__hl_slot = {prelude}::{operation}(*__hl_slot, __hl_rhs); }}"
 ));
            }
            Stmt::Return { value, span, .. } => match value {
                Some(Expr::OrMatch {
                    expr,
                    err_name,
                    arms,
                    span: om_span,
                }) => {
                    let inferred = self.infer_expr_type(value.as_ref().unwrap());
                    self.emit_or_match_stmt(
                        expr,
                        err_name.as_deref(),
                        arms,
                        *om_span,
                        "let __phos_or_match = ",
                        ";",
                    );
                    let tmp = Expr::Ident("__phos_or_match".to_string(), *span);
                    self.declare("__phos_or_match", inferred, VarMode::Owned);
                    self.emit_return_value(&tmp, *span);
                }
                Some(v) => self.emit_return_value(v, *span),
                None if self.current_fn_returns_unit_result => {
                    self.emit_line(*span, "return Ok(());")
                }
                None => self.emit_line(*span, "return;"),
            },
            Stmt::ComptimeIf { .. } => unreachable!("comptime before codegen"),
            Stmt::If {
                branches,
                else_body,
                span,
            } => {
                let mut negated_none_targets = Vec::new();
                for (idx, (cond, body)) in branches.iter().enumerate() {
                    let kw = if idx == 0 { "if" } else { "} else if" };
                    self.push_scope();
                    for t in &negated_none_targets {
                        if let Some(raw_ty) = self.lookup_target_raw_type(t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t.clone(), inner.clone());
                        }
                    }
                    let c = self.lower_expr(cond);
                    self.emit_line(cond.span(), &format!("{kw} {c} {{"));
                    self.indent += 1;
                    for t in extract_not_none_targets(cond) {
                        if let Some(raw_ty) = self.lookup_target_raw_type(&t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t, inner.clone());
                        }
                    }
                    for s in body {
                        self.emit_stmt(s);
                    }
                    self.pop_scope();
                    self.indent -= 1;
                    negated_none_targets.extend(extract_is_none_targets(cond));
                }
                if let Some(eb) = else_body {
                    self.emit_line(*span, "} else {");
                    self.indent += 1;
                    self.push_scope();
                    for t in &negated_none_targets {
                        if let Some(raw_ty) = self.lookup_target_raw_type(t)
                            && let Some(inner) = is_optional_type(&raw_ty)
                        {
                            self.add_smart_cast(t.clone(), inner.clone());
                        }
                    }
                    for s in eb {
                        self.emit_stmt(s);
                    }
                    self.pop_scope();
                    self.indent -= 1;
                }
                self.emit_line(*span, "}");

                // Early-exit guard smart-cast: `if x == None: return/break/continue`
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
            }
            Stmt::While { cond, body, span } => {
                let c = self.lower_expr(cond);
                self.emit_line(*span, &format!("while {c} {{"));
                self.indent += 1;
                self.push_scope();
                for s in body {
                    self.emit_stmt(s);
                }
                self.pop_scope();
                self.indent -= 1;
                self.emit_line(*span, "}");
            }
            Stmt::Break { span } => self.emit_line(*span, "break;"),
            Stmt::Continue { span } => self.emit_line(*span, "continue;"),
            Stmt::For {
                second,
                var,
                iter,
                body,
                span,
                ..
            } => {
                let mut it = self.lower_expr(iter);
                let borrowed = !matches!(
                    iter,
                    Expr::Range { .. }
                        | Expr::Attach {
                            kind: AttachKind::Take,
                            ..
                        }
                );
                if borrowed {
                    it = format!("({it}).iter()");
                }
                let binding = second
                    .as_ref()
                    .map_or_else(|| var.clone(), |v| format!("({var},{v})"));
                self.emit_line(*span, &format!("for {binding} in {it} {{"));
                self.indent += 1;
                let (first_ty, second_ty) =
                    iter.iteration_types(self.infer_expr_type(iter), second.is_some());
                self.push_scope();
                for (name, ty) in std::iter::once(var)
                    .chain(second)
                    .zip([first_ty, second_ty])
                {
                    if borrowed && ty.as_ref().and_then(WideNumberKind::from_type).is_some() {
                        self.declare(name, ty, VarMode::BorrowRead);
                    } else {
                        self.declare(name, ty, VarMode::Owned);
                        self.scopes
                            .last_mut()
                            .unwrap()
                            .insert(name.clone(), borrowed);
                    }
                }
                for s in body {
                    self.emit_stmt(s);
                }
                self.pop_scope();
                self.indent -= 1;
                self.emit_line(*span, "}");
            }
            Stmt::Match {
                scrutinee,
                arms,
                span,
            } => {
                let Some(scrutinee) = scrutinee else {
                    for (i, arm) in arms.iter().enumerate() {
                        let head = self.condition_head(i, &arm.pattern);
                        self.emit_line(arm.span, &format!("{head} {{"));
                        self.indent += 1;
                        self.push_scope();
                        match &arm.body {
                            MatchBody::Expr(e) => {
                                let v = self.lower_expr(e);
                                self.emit_line(arm.span, &format!("{v};"));
                            }
                            MatchBody::Block(b) => {
                                for s in b {
                                    self.emit_stmt(s);
                                }
                            }
                        }
                        self.pop_scope();
                        self.indent -= 1;
                        self.emit_line(arm.span, "}");
                    }
                    return;
                };
                let scrut_ty = self.infer_expr_type(scrutinee);
                let mode = self.match_mode_for_scrutinee(scrutinee, scrut_ty.as_ref());
                let sc = self.lower_match_scrutinee(scrutinee, mode);
                self.emit_line(*span, &format!("match {sc} {{"));
                self.indent += 1;
                for arm in arms {
                    let (pat, copy_derefs) =
                        self.lower_pattern_for_mode(&arm.pattern, scrut_ty.as_ref(), mode);
                    match &arm.body {
                        MatchBody::Expr(e) => {
                            self.push_scope();
                            self.declare_pattern_bindings(&arm.pattern, scrut_ty.as_ref(), mode);
                            let val = self.lower_expr(e);
                            self.pop_scope();
                            let prologue = format_copy_derefs(&copy_derefs);
                            self.emit_line(arm.span, &format!("{pat} => {{ {prologue}{val}; }}"));
                        }
                        MatchBody::Block(stmts) => {
                            self.emit_line(arm.span, &format!("{pat} => {{"));
                            self.indent += 1;
                            self.push_scope();
                            self.declare_pattern_bindings(&arm.pattern, scrut_ty.as_ref(), mode);
                            for (name, is_mut) in &copy_derefs {
                                let kw = if *is_mut { "mut " } else { "" };
                                self.emit_line(arm.span, &format!("let {kw}{name} = *{name};"));
                            }
                            for s in stmts {
                                self.emit_stmt(s);
                            }
                            self.pop_scope();
                            self.indent -= 1;
                            self.emit_line(arm.span, "}");
                        }
                    }
                }
                self.indent -= 1;
                self.emit_line(*span, "}");
            }
            Stmt::Wait { tasks, span } => self.emit_wait(tasks, *span),
            Stmt::Start { tasks, .. } => self.emit_tasks(tasks, false),
            Stmt::Drop { expr, span } => {
                let e = self.lower_expr(expr);
                self.emit_line(*span, &format!("std::mem::drop({e});"));
            }
            Stmt::Expr { expr, span } => {
                if matches!(expr, Expr::Call { callee, args, .. } if args.is_empty() && matches!(callee.as_ref(), Expr::Ident(name, _) if name == TIMED_TEST_CLOCK_INTRINSIC))
                {
                    self.current_timed_test = true;
                    // Record failure at the assertion boundary even when Rust cannot unwind.
                    // A normal return (or other unwinding panic) still uses the guard.
                    self.emit_line(*span, r#"struct __PhosTestClock(std::time::Instant, std::sync::Once); impl __PhosTestClock { fn finish(&self) { self.1.call_once(|| { let ns = self.0.elapsed().as_nanos(); if let Some(path) = std::env::var_os("PHOS_TEST_DURATION") { let _ = std::fs::write(path, ns.to_string()); } }); } } impl Drop for __PhosTestClock { fn drop(&mut self) { self.finish(); } } #[allow(non_snake_case)] let __PhosTestClockGuard = __PhosTestClock(std::time::Instant::now(), std::sync::Once::new()); #[allow(non_snake_case)] let __PhosTestClockRef = &__PhosTestClockGuard;"#);
                    return;
                }
                if let Expr::OrMatch {
                    expr: inner,
                    err_name,
                    arms,
                    span: om_span,
                } = expr
                {
                    self.emit_or_match_stmt(inner, err_name.as_deref(), arms, *om_span, "", ";");
                    return;
                }
                if let Expr::OrElse {
                    expr: lhs,
                    fallback,
                    span: oe_span,
                } = expr
                {
                    let (e, _) = self.lower_or_else_for_binding(lhs, fallback, *oe_span, false);
                    self.emit_line(*span, &format!("{e};"));
                    return;
                }
                let e = self.lower_expr(expr);
                self.emit_line(*span, &format!("{e};"));
            }
        }
    }

    fn lower_borrowed_return(&mut self, value: &Expr, mutable: bool) -> String {
        if let Expr::Attach {
            expr,
            kind: AttachKind::Read | AttachKind::Mut,
            ..
        } = value
        {
            return self.lower_borrowed_return(expr, mutable);
        }
        if value.is_slice_range() {
            return if mutable {
                format!("&mut {}", self.lower_lvalue(value))
            } else {
                self.lower_expr(value)
            };
        }
        let raw = self.lower_expr(value);
        let prefix = if mutable { "&mut " } else { "&" };
        if matches!(value, Expr::Field { .. } | Expr::Index { .. }) {
            format!("{prefix}{raw}")
        } else {
            format!("{prefix}*({raw})")
        }
    }

    // Only Phos error aggregations opt into From. Rust also provides unrelated
    // conversions such as bool -> i64, which must not change a failure payload.
    fn converts_errors(&self, ty: &TypeExpr) -> bool {
        let TypeExpr::Named { path, .. } = ty else {
            return false;
        };
        match path.as_slice() {
            [name] => name == "AnyErr" || self.converting_errors.contains(name),
            [module, name] => self
                .external_apis
                .get(module)
                .is_some_and(|api| api.enum_from_errors.contains_key(name)),
            _ => false,
        }
    }

    fn emit_return_value(&mut self, v: &Expr, span: Span) {
        let ret_clone = self.current_fn_ret.clone();
        let Some(r) = ret_clone else {
            let e = self.lower_expr(v);
            self.emit_line(span, &format!("return {e};"));
            return;
        };

        if r.attach.is_none() && WideNumberKind::from_type(&r.ty).is_some() {
            let value = self.lower_expr_for_expected(v, Some(&r.ty));
            self.emit_line(span, &format!("return {value};"));
            return;
        }

        if matches!(r.attach, Some(AttachKind::Read | AttachKind::Mut)) {
            if r.attach == Some(AttachKind::Read)
                && let Expr::OrElse {
                    expr,
                    fallback,
                    span: oe_span,
                } = v
            {
                let (e, _) = self.lower_or_else_for_binding(expr, fallback, *oe_span, true);
                self.emit_line(span, &format!("return {e};"));
                return;
            }
            let target_mode = if r.attach == Some(AttachKind::Mut) {
                VarMode::BorrowMut
            } else {
                VarMode::BorrowRead
            };
            if let Expr::Match {
                scrutinee, arms, ..
            } = v
            {
                let e = self.lower_match_expr(scrutinee.as_deref(), arms, target_mode);
                self.emit_line(span, &format!("return {e};"));
                return;
            }
            let e = self.lower_borrowed_return(v, r.attach == Some(AttachKind::Mut));
            self.emit_line(span, &format!("return {e};"));
            return;
        }

        if let Some((ok_ty, err_ty)) = is_result_type(&r.ty) {
            if is_explicit_err(v)
                && let Expr::Call { args, .. } = v
                && let Some(arg) = args.first()
            {
                let inner = if is_none_type(err_ty) && is_none_literal(&arg.value) {
                    "()".to_owned()
                } else if self.converts_errors(err_ty) {
                    format!("({}).into()", self.lower_expr(&arg.value))
                } else {
                    self.lower_expr_for_expected(&arg.value, Some(err_ty))
                };
                self.emit_line(span, &format!("return Err({inner});"));
                return;
            }
            if is_explicit_ok(v)
                && let Expr::Call { args, .. } = v
                && let Some(arg) = args.first()
            {
                if is_none_type(ok_ty) && is_none_literal(&arg.value) {
                    self.emit_line(span, "return Ok(());");
                } else {
                    let inner = self.lower_expr_for_expected(&arg.value, Some(ok_ty));
                    self.emit_line(span, &format!("return Ok({inner});"));
                }
                return;
            }
            if is_none_type(ok_ty) {
                if is_none_literal(v) {
                    self.emit_line(span, "return Ok(());");
                } else {
                    let e = self.lower_expr(v);
                    self.emit_line(span, &format!("return Ok({e});"));
                }
                return;
            }
            if is_optional_type(ok_ty).is_some() && !is_nested_optional(ok_ty) {
                let inner_expr = self.lower_expr_for_expected(v, Some(ok_ty));
                self.emit_line(span, &format!("return Ok({inner_expr});"));
                return;
            }
            let e = self.lower_expr_for_expected(v, Some(ok_ty));
            self.emit_line(span, &format!("return Ok({e});"));
            return;
        }

        if is_optional_type(&r.ty).is_some() {
            let e = self.lower_expr_for_expected(v, Some(&r.ty));
            self.emit_line(span, &format!("return {e};"));
            return;
        }

        if is_none_type(&r.ty) && is_none_literal(v) {
            self.emit_line(span, "return ();");
            return;
        }

        let e = if let Expr::Match {
            scrutinee, arms, ..
        } = v
        {
            self.lower_match_expr(scrutinee.as_deref(), arms, VarMode::Owned)
        } else {
            self.lower_expr(v)
        };
        self.emit_line(span, &format!("return {e};"));
    }

    fn emit_or_match_stmt(
        &mut self,
        expr: &Expr,
        err_name: Option<&str>,
        arms: &[MatchArm],
        span: Span,
        prefix: &str,
        suffix: &str,
    ) {
        let err_ty = self
            .infer_expr_type(expr)
            .and_then(|t| is_result_type(&t).map(|(_, e)| e.clone()));
        let e = self.lower_expr(expr);
        self.emit_line(span, &format!("{prefix}match {e} {{"));
        self.indent += 1;
        self.emit_line(span, "Ok(__phos_ok) => __phos_ok,");
        if let Some(name) = err_name {
            self.emit_line(span, &format!("Err({name}) => match {name} {{"));
            self.indent += 1;
        }
        for arm in arms {
            self.push_scope();
            let pat = self.error_pattern(&arm.pattern, err_name, err_ty.as_ref());
            match &arm.body {
                MatchBody::Expr(arm_expr) => {
                    let val = self.lower_expr(arm_expr);
                    self.pop_scope();
                    self.emit_line(arm.span, &format!("{pat} => {val},"));
                }
                MatchBody::Block(stmts) => {
                    self.emit_line(arm.span, &format!("{pat} => {{"));
                    self.indent += 1;
                    self.emit_block_as_expr_stmts(stmts);
                    self.pop_scope();
                    self.indent -= 1;
                    self.emit_line(arm.span, "}");
                }
            }
        }
        if err_name.is_some() {
            self.indent -= 1;
            self.emit_line(span, "}");
        }
        self.indent -= 1;
        self.emit_line(span, &format!("}}{suffix}"));
    }

    fn emit_block_as_expr_stmts(&mut self, stmts: &[Stmt]) {
        if stmts.is_empty() {
            return;
        }
        let last_idx = stmts.len() - 1;
        for s in &stmts[..last_idx] {
            self.emit_stmt(s);
        }
        match &stmts[last_idx] {
            Stmt::Expr { expr, span } => {
                if let Expr::OrMatch {
                    expr: inner,
                    err_name,
                    arms,
                    span: om_span,
                } = expr
                {
                    self.emit_or_match_stmt(inner, err_name.as_deref(), arms, *om_span, "", "");
                } else {
                    let e = self.lower_expr(expr);
                    self.emit_line(*span, &e);
                }
            }
            other => self.emit_stmt(other),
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
                let (found, generics) = if tp.len() == 1 {
                    (
                        self.enum_variants
                            .get(&tp[0])
                            .and_then(|vs| vs.get(variant_name)),
                        self.struct_generics.get(&tp[0]),
                    )
                } else {
                    let api = ModuleApi::resolve_route(&self.external_apis, &tp[0]);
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
        }
    }

    fn collect_pattern_bindings_meta(
        &self,
        pat: &Pattern,
        scrut_ty: Option<&TypeExpr>,
        shorthand: bool,
        mode: MatchMode,
        out: &mut Vec<(String, Option<TypeExpr>, VarMode)>,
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
                let var_mode = match mode {
                    MatchMode::Take => VarMode::Owned,
                    MatchMode::Mut => VarMode::BorrowMut,
                    MatchMode::Read => {
                        if bound_ty.as_ref().is_some_and(|t| self.is_copy_type_ctx(t)) {
                            VarMode::Owned
                        } else {
                            VarMode::BorrowRead
                        }
                    }
                };
                out.push((name.clone(), bound_ty, var_mode));
            }
            Pattern::Variant { path, bindings, .. } => {
                let field_tys = self.resolve_variant_field_types(scrut_ty, path);
                for (idx, b) in bindings.iter().enumerate() {
                    let fty = field_tys.get(idx).and_then(|t| t.as_ref());
                    self.collect_pattern_bindings_meta(b, fty, false, mode, out);
                }
            }
            _ => {}
        }
    }

    fn declare_pattern_bindings(
        &mut self,
        pat: &Pattern,
        scrut_ty: Option<&TypeExpr>,
        mode: MatchMode,
    ) {
        let mut entries = Vec::new();
        self.collect_pattern_bindings_meta(pat, scrut_ty, true, mode, &mut entries);
        for (name, bound_ty, var_mode) in entries {
            self.declare(&name, bound_ty, var_mode);
            if var_mode != VarMode::Owned {
                self.mark_borrowed(&name);
            }
            if var_mode == VarMode::BorrowRead {
                self.read_only.last_mut().unwrap().insert(name);
            }
        }
    }

    fn is_place_field_expr(&self, object: &Expr, field: &str) -> bool {
        if let Expr::Ident(obj_name, _) = object
            && self.is_local_type_name(obj_name)
        {
            return false;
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
            return false;
        }
        let _ = field;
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
            Expr::Ident(n, _) if n != "None" && self.is_declared(n) => {
                if scrut_ty.is_some_and(|t| self.is_copy_type_ctx(t)) {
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
                if scrut_ty.is_some_and(|t| self.is_copy_type_ctx(t)) {
                    MatchMode::Take
                } else {
                    MatchMode::Read
                }
            }
            Expr::Index { .. } => {
                if scrut_ty.is_some_and(|t| self.is_copy_type_ctx(t)) {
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
            Expr::Try { .. } if self.is_expr_borrowed_ref(scrutinee) => MatchMode::Read,
            _ => MatchMode::Take,
        }
    }

    fn lower_match_scrutinee(&mut self, scrutinee: &Expr, mode: MatchMode) -> String {
        match mode {
            MatchMode::Read => {
                if matches!(
                    scrutinee,
                    Expr::Attach {
                        kind: AttachKind::Read,
                        ..
                    }
                ) {
                    return self.lower_expr(scrutinee);
                }
                if let Expr::Call { callee, .. } = scrutinee
                    && self.lookup_call_return(callee).and_then(|r| r.attach)
                        == Some(AttachKind::Read)
                {
                    return self.lower_expr(scrutinee);
                }
                if self.is_smart_cast_non_copy(scrutinee) || self.is_expr_borrowed_ref(scrutinee) {
                    return self.lower_expr_as_ref(scrutinee);
                }
                if let Expr::Ident(n, _) = scrutinee
                    && matches!(
                        self.lookup_var_mode(n),
                        VarMode::BorrowRead | VarMode::BorrowMut
                    )
                {
                    return format!("&*{n}");
                }
                format!("&{}", self.lower_expr(scrutinee))
            }
            MatchMode::Mut => {
                if matches!(
                    scrutinee,
                    Expr::Attach {
                        kind: AttachKind::Mut,
                        ..
                    }
                ) {
                    return self.lower_expr(scrutinee);
                }
                if let Expr::Call { callee, .. } = scrutinee
                    && self.lookup_call_return(callee).and_then(|r| r.attach)
                        == Some(AttachKind::Mut)
                {
                    return self.lower_expr(scrutinee);
                }
                if let Expr::Ident(n, _) = scrutinee
                    && self.lookup_var_mode(n) == VarMode::BorrowMut
                {
                    return format!("&mut *{n}");
                }
                format!("&mut {}", self.lower_expr(scrutinee))
            }
            MatchMode::Take => {
                if let Expr::Ident(n, _) = scrutinee
                    && matches!(
                        self.lookup_var_mode(n),
                        VarMode::BorrowRead | VarMode::BorrowMut
                    )
                {
                    return format!("*{n}");
                }
                self.lower_expr(scrutinee)
            }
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
            self.collect_pattern_bindings_meta(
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
                    && let Some((_, ty, _)) = arm_bindings.iter().find(|(bn, _, _)| bn == n)
                    && ty.is_some()
                {
                    return ty.clone();
                }
                if let Some(t) = self.infer_expr_type(e) {
                    return Some(t);
                }
            }
        }
        None
    }

    fn match_expr_result_mode(&self, scrutinee: Option<&Expr>, arms: &[MatchArm]) -> VarMode {
        let scrut_ty = scrutinee.and_then(|e| self.infer_expr_type(e));
        let mode = scrutinee
            .map(|e| self.match_mode_for_scrutinee(e, scrut_ty.as_ref()))
            .unwrap_or(MatchMode::Take);
        let mut saw_any = false;
        let mut all_mut = true;
        let mut all_borrow = true;
        for arm in arms {
            let mut arm_bindings = Vec::new();
            self.collect_pattern_bindings_meta(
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
            let m = self.arm_expr_result_mode(e, &arm_bindings);
            if m != VarMode::BorrowMut {
                all_mut = false;
            }
            if m == VarMode::Owned {
                all_borrow = false;
            }
        }
        if !saw_any {
            VarMode::Owned
        } else if all_mut {
            VarMode::BorrowMut
        } else if all_borrow {
            VarMode::BorrowRead
        } else {
            VarMode::Owned
        }
    }

    fn arm_expr_result_mode(
        &self,
        expr: &Expr,
        arm_bindings: &[(String, Option<TypeExpr>, VarMode)],
    ) -> VarMode {
        match expr {
            Expr::Attach {
                kind: AttachKind::Take | AttachKind::Copy,
                ..
            } => VarMode::Owned,
            Expr::Attach {
                kind: AttachKind::Read,
                ..
            } => VarMode::BorrowRead,
            Expr::Attach {
                kind: AttachKind::Mut,
                ..
            } => VarMode::BorrowMut,
            Expr::Ident(n, _) if n != "None" => {
                if let Some((_, ty, vm)) = arm_bindings.iter().find(|(bn, _, _)| bn == n) {
                    if ty.as_ref().is_some_and(|t| self.is_copy_type_ctx(t)) {
                        return VarMode::Owned;
                    }
                    return *vm;
                }
                if self.is_declared(n) {
                    if self
                        .lookup_var_type(n)
                        .as_ref()
                        .is_some_and(|t| self.is_copy_type_ctx(t))
                    {
                        return VarMode::Owned;
                    }
                    return VarMode::BorrowRead;
                }
                VarMode::Owned
            }
            Expr::Field {
                object,
                field,
                inferred_variant: false,
                ..
            } if self.is_place_field_expr(object, field) => {
                if let Some(root) = expr_root_ident(object)
                    && let Some((_, _, vm)) = arm_bindings.iter().find(|(bn, _, _)| bn == root)
                    && *vm == VarMode::Owned
                {
                    return VarMode::Owned;
                }
                if self
                    .infer_expr_type(expr)
                    .is_some_and(|t| self.is_copy_type_ctx(&t))
                {
                    VarMode::Owned
                } else {
                    VarMode::BorrowRead
                }
            }
            Expr::Call { callee, .. } => {
                match self.lookup_call_return(callee).and_then(|r| r.attach) {
                    Some(AttachKind::Read) => VarMode::BorrowRead,
                    Some(AttachKind::Mut) => VarMode::BorrowMut,
                    _ => VarMode::Owned,
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.match_expr_result_mode(scrutinee.as_deref(), arms),
            _ => VarMode::Owned,
        }
    }

    fn lower_match_arm_expr(&mut self, expr: &Expr, result_mode: VarMode) -> String {
        match result_mode {
            VarMode::Owned => {
                let ty = self.infer_expr_type(expr);
                if ty.as_ref().and_then(WideNumberKind::from_type).is_some() {
                    self.lower_expr_for_expected(expr, ty.as_ref())
                } else {
                    self.lower_expr(expr)
                }
            }
            VarMode::BorrowRead => {
                if matches!(
                    expr,
                    Expr::Attach {
                        kind: AttachKind::Read,
                        ..
                    }
                ) {
                    return self.lower_expr(expr);
                }
                if let Expr::Ident(n, _) = expr {
                    if matches!(
                        self.lookup_var_mode(n),
                        VarMode::BorrowRead | VarMode::BorrowMut
                    ) {
                        return format!("&*{n}");
                    }
                    return format!("&{}", self.lower_expr(expr));
                }
                if let Expr::Call { callee, .. } = expr {
                    match self.lookup_call_return(callee).and_then(|r| r.attach) {
                        Some(AttachKind::Read) => return self.lower_expr(expr),
                        Some(AttachKind::Mut) => return format!("&*({})", self.lower_expr(expr)),
                        _ => {}
                    }
                }
                if let Expr::Match {
                    scrutinee, arms, ..
                } = expr
                {
                    return self.lower_match_expr(scrutinee.as_deref(), arms, VarMode::BorrowRead);
                }
                if self.is_smart_cast_non_copy(expr) || self.is_expr_borrowed_ref(expr) {
                    return self.lower_expr_as_ref(expr);
                }
                format!("&{}", self.lower_expr(expr))
            }
            VarMode::BorrowMut => {
                if matches!(
                    expr,
                    Expr::Attach {
                        kind: AttachKind::Mut,
                        ..
                    }
                ) {
                    return self.lower_expr(expr);
                }
                if let Expr::Ident(n, _) = expr {
                    if self.lookup_var_mode(n) == VarMode::BorrowMut {
                        return format!("&mut *{n}");
                    }
                    return format!("&mut {}", self.lower_expr(expr));
                }
                if let Expr::Call { callee, .. } = expr
                    && self.lookup_call_return(callee).and_then(|r| r.attach)
                        == Some(AttachKind::Mut)
                {
                    return self.lower_expr(expr);
                }
                if let Expr::Match {
                    scrutinee, arms, ..
                } = expr
                {
                    return self.lower_match_expr(scrutinee.as_deref(), arms, VarMode::BorrowMut);
                }
                format!("&mut {}", self.lower_expr(expr))
            }
        }
    }

    fn lower_inline_block_expr_for_match(
        &mut self,
        stmts: &[Stmt],
        copy_derefs: &[(String, bool)],
        result_mode: VarMode,
    ) -> String {
        let saved_out = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        let saved_line = self.rs_line;
        self.indent = 0;
        for (name, is_mut) in copy_derefs {
            let kw = if *is_mut { "mut " } else { "" };
            self.emit_raw_line(&format!("let {kw}{name} = *{name};"));
        }
        if !stmts.is_empty() {
            let last_idx = stmts.len() - 1;
            for s in &stmts[..last_idx] {
                self.emit_stmt(s);
            }
            match &stmts[last_idx] {
                Stmt::Expr { expr, span } => {
                    if let Expr::OrMatch {
                        expr: inner,
                        err_name,
                        arms,
                        span: om_span,
                    } = expr
                    {
                        self.emit_or_match_stmt(inner, err_name.as_deref(), arms, *om_span, "", "");
                    } else {
                        let e = self.lower_match_arm_expr(expr, result_mode);
                        self.emit_line(*span, &e);
                    }
                }
                other => self.emit_stmt(other),
            }
        }
        let inner = std::mem::replace(&mut self.out, saved_out);
        self.indent = saved_indent;
        self.rs_line = saved_line;
        format!("{{ {} }}", inner.trim())
    }

    fn lower_match_expr(
        &mut self,
        scrutinee: Option<&Expr>,
        arms: &[MatchArm],
        result_mode: VarMode,
    ) -> String {
        let Some(scrutinee) = scrutinee else {
            let mut chain = String::new();
            for (i, arm) in arms.iter().enumerate() {
                let head = self.condition_head(i, &arm.pattern);
                let rhs = match &arm.body {
                    MatchBody::Expr(e) => {
                        format!("{{ {} }}", self.lower_match_arm_expr(e, result_mode))
                    }
                    MatchBody::Block(stmts) => {
                        self.lower_inline_block_expr_for_match(stmts, &[], result_mode)
                    }
                };
                chain.push_str(&format!("{head} {rhs} "));
            }
            return format!("{{ {chain} }}");
        };
        let scrut_ty = self.infer_expr_type(scrutinee);
        let mode = self.match_mode_for_scrutinee(scrutinee, scrut_ty.as_ref());
        let sc = self.lower_match_scrutinee(scrutinee, mode);
        let mut parts = Vec::new();
        for arm in arms {
            let (pat, copy_derefs) =
                self.lower_pattern_for_mode(&arm.pattern, scrut_ty.as_ref(), mode);
            self.push_scope();
            self.declare_pattern_bindings(&arm.pattern, scrut_ty.as_ref(), mode);
            let rhs = match &arm.body {
                MatchBody::Expr(e) => {
                    let body = self.lower_match_arm_expr(e, result_mode);
                    if copy_derefs.is_empty() {
                        body
                    } else {
                        format!("{{ {}{body} }}", format_copy_derefs(&copy_derefs))
                    }
                }
                MatchBody::Block(stmts) => {
                    self.lower_inline_block_expr_for_match(stmts, &copy_derefs, result_mode)
                }
            };
            self.pop_scope();
            parts.push(format!("{pat} => {rhs}"));
        }
        format!("match {sc} {{ {} }}", parts.join(", "))
    }

    fn lower_lvalue(&mut self, expr: &Expr) -> String {
        match expr {
            Expr::Ident(n, _) => n.clone(),
            Expr::Field { object, field, .. } => format!("{}.{field}", self.lower_lvalue(object)),
            Expr::Index { object, index, .. } => {
                let o = self.lower_lvalue(object);
                let idx = self.lower_index(index);
                format!("({o})[{idx}]")
            }
            other => self.lower_expr_raw(other),
        }
    }

    fn lower_index(&mut self, index: &Expr) -> String {
        if let Expr::Range {
            start,
            end,
            inclusive,
            ..
        } = index
        {
            let op = if *inclusive { "..=" } else { ".." };
            let start = self.lower_expr(start);
            let end = self.lower_expr(end);
            format!("usize::try_from({start}).unwrap(){op}usize::try_from({end}).unwrap()")
        } else {
            format!("({}) as usize", self.lower_expr(index))
        }
    }

    fn lower_expr_for_expected(&mut self, expr: &Expr, expected: Option<&TypeExpr>) -> String {
        if let Expr::If {
            branches,
            else_body,
            span,
        } = expr
        {
            return self.lower_if_expr(branches, else_body, *span, expected, false);
        }
        let Some(exp_ty) = expected else {
            return self.lower_expr(expr);
        };
        if WideNumberKind::from_type(exp_ty).is_some() {
            match expr {
                Expr::Ident(name, _)
                    if matches!(
                        self.lookup_var_mode(name),
                        VarMode::BorrowRead | VarMode::BorrowMut
                    ) =>
                {
                    return format!("(*{name}).clone()");
                }
                Expr::Attach {
                    kind: AttachKind::Read | AttachKind::Mut,
                    ..
                } => {
                    return format!("(*({})).clone()", self.lower_expr(expr));
                }
                Expr::Field { .. } | Expr::Index { .. } => {
                    return format!("({}).clone()", self.lower_expr(expr));
                }
                Expr::Call { callee, .. }
                    if matches!(
                        self.lookup_call_return(callee).and_then(|ret| ret.attach),
                        Some(AttachKind::Read | AttachKind::Mut)
                    ) =>
                {
                    return format!("(*({})).clone()", self.lower_expr(expr));
                }
                _ => {}
            }
        }
        if let Some(payload) = is_optional_type(exp_ty)
            && !is_nested_optional(exp_ty)
        {
            if is_none_literal(expr) {
                return "None".to_string();
            }
            if is_explicit_some(expr) {
                if WideNumberKind::from_type(payload).is_some()
                    && let Expr::Call { args, .. } = expr
                    && let [arg] = args.as_slice()
                {
                    return format!(
                        "Some({})",
                        self.lower_expr_for_expected(&arg.value, Some(payload))
                    );
                }
                return self.lower_expr(expr);
            }
            if self
                .infer_expr_type(expr)
                .is_some_and(|t| is_optional_type(&t).is_some())
            {
                return if let Expr::Match {
                    scrutinee, arms, ..
                } = expr
                {
                    self.lower_match_expr(scrutinee.as_deref(), arms, VarMode::Owned)
                } else {
                    self.lower_expr(expr)
                };
            }
            let inner = if WideNumberKind::from_type(payload).is_some() {
                self.lower_expr_for_expected(expr, Some(payload))
            } else if let Expr::Match {
                scrutinee, arms, ..
            } = expr
            {
                self.lower_match_expr(scrutinee.as_deref(), arms, VarMode::Owned)
            } else {
                self.lower_expr(expr)
            };
            return format!("Some({inner})");
        }
        if let Expr::Match {
            scrutinee, arms, ..
        } = expr
        {
            return self.lower_match_expr(scrutinee.as_deref(), arms, VarMode::Owned);
        }
        self.lower_expr(expr)
    }

    fn is_expr_borrowed_ref(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Try { expr: inner, .. } => {
                self.is_behind_borrow(inner)
                    && self
                        .infer_expr_type(inner)
                        .is_some_and(|t| is_optional_type(&t).is_some())
                    && self.infer_expr_type(expr).is_none_or(|t| !is_copy_type(&t))
            }
            Expr::Attach {
                kind: AttachKind::Read,
                ..
            } => true,
            Expr::Match {
                scrutinee, arms, ..
            } => self.match_expr_result_mode(scrutinee.as_deref(), arms) == VarMode::BorrowRead,
            _ => false,
        }
    }

    fn read_type(&self, ty: &TypeExpr) -> String {
        if let TypeExpr::Named { path, args, .. } = ty
            && path.len() == 1
            && matches!(path[0].as_str(), "List" | "list")
            && let [element] = args.as_slice()
        {
            return format!("&[{}]", self.lower_type(element));
        }
        format!("&{}", self.lower_type(ty))
    }

    fn lower_type(&self, ty: &TypeExpr) -> String {
        match ty {
            TypeExpr::Optional { inner, .. } => format!("Option<{}>", self.lower_type(inner)),
            TypeExpr::FnType { params, ret, .. } => {
                let ps: Vec<String> = params
                    .iter()
                    .map(|p| {
                        let base = self.lower_type(p);
                        if is_type_copy(p, &self.type_info, &self.dep_type_infos) {
                            base
                        } else {
                            self.read_type(p)
                        }
                    })
                    .collect();
                let ret_s = match ret {
                    Some(r) => format!(" -> {}", self.lower_type(r)),
                    None => String::new(),
                };
                format!("fn({}){ret_s}", ps.join(", "))
            }
            TypeExpr::Named { path, args, .. } => {
                if ty.is_slice()
                    && let [element] = args.as_slice()
                {
                    return format!("[{}]", self.lower_type(element));
                }
                let base = if crate::copyability::is_std_vec_deque(path) {
                    "::std::collections::VecDeque".to_string()
                } else if path.len() == 1 {
                    match path[0].as_str() {
                        "Int" | "I64" => "i64".to_string(),
                        "Float" | "F64" => "f64".to_string(),
                        "Bool" => "bool".to_string(),
                        "Str" | "str" => "String".to_string(),
                        "AnyErr" => "phos_runtime::prelude::AnyErr".into(),
                        "Char" => "char".to_string(),
                        "I8" => "i8".to_string(),
                        "I16" => "i16".to_string(),
                        "I32" => "i32".to_string(),
                        "I128" => "i128".to_string(),
                        "U8" => "u8".to_string(),
                        "U16" => "u16".to_string(),
                        "U32" => "u32".to_string(),
                        "U64" => "u64".to_string(),
                        "U128" => "u128".to_string(),
                        name if WideNumberKind::from_name(name).is_some() => {
                            format!("{}::{name}", self.prelude_path())
                        }
                        "Usize" => "usize".to_string(),
                        "F32" => "f32".to_string(),
                        "List" | "list" => "Vec".to_string(),
                        "Map" | "map" => "std::collections::BTreeMap".to_string(),
                        "None" => "()".to_string(),
                        other => crate::data_types_check::number(other)
                            .unwrap_or_else(|| other.to_string()),
                    }
                } else {
                    path.join("::")
                };
                if args.is_empty() {
                    base
                } else {
                    let rendered: Vec<String> = args.iter().map(|a| self.lower_type(a)).collect();
                    format!("{base}<{}>", rendered.join(", "))
                }
            }
        }
    }

    fn condition_head(&mut self, i: usize, p: &Pattern) -> String {
        let prefix = if i == 0 { "" } else { "else " };
        if let Pattern::Condition(e) = p {
            format!("{prefix}if {}", self.lower_expr(e))
        } else {
            prefix.into()
        }
    }
    fn error_pattern(
        &mut self,
        pattern: &Pattern,
        name: Option<&str>,
        ty: Option<&TypeExpr>,
    ) -> String {
        // Anonymous arms match Err(pattern) directly, without shadowing a user variable.
        let (pat, _) = self.lower_pattern(pattern, ty, MatchMode::Take, name.is_none());
        if let Some(name) = name {
            self.declare(name, ty.cloned(), VarMode::Owned);
        }
        self.declare_pattern_bindings(pattern, ty, MatchMode::Take);
        pat
    }

    fn lower_pattern_for_mode(
        &self,
        pat: &Pattern,
        scrut_ty: Option<&TypeExpr>,
        mode: MatchMode,
    ) -> (String, Vec<(String, bool)>) {
        self.lower_pattern(pat, scrut_ty, mode, false)
    }

    fn lower_pattern(
        &self,
        pat: &Pattern,
        scrut_ty: Option<&TypeExpr>,
        mode: MatchMode,
        wrap_error: bool,
    ) -> (String, Vec<(String, bool)>) {
        let mut guards = Vec::new();
        let mut copy_derefs = Vec::new();
        let pat_str =
            self.lower_pattern_inner(pat, scrut_ty, true, mode, &mut guards, &mut copy_derefs);
        let pat_str = if wrap_error {
            format!("Err({pat_str})")
        } else {
            pat_str
        };
        if guards.is_empty() {
            (pat_str, copy_derefs)
        } else {
            let cond = guards
                .into_iter()
                .map(|(v, lit)| format!("{v}.as_str() == {lit}"))
                .collect::<Vec<_>>()
                .join(" && ");
            (format!("{pat_str} if {cond}"), copy_derefs)
        }
    }

    fn lower_pattern_inner(
        &self,
        pat: &Pattern,
        scrut_ty: Option<&TypeExpr>,
        shorthand: bool,
        mode: MatchMode,
        guards: &mut Vec<(String, String)>,
        copy_derefs: &mut Vec<(String, bool)>,
    ) -> String {
        let is_single_opt = scrut_ty
            .is_some_and(|t| is_optional_type(t).is_some() && shorthand && !is_nested_optional(t));
        // Phos strings are owned at runtime, but their constants are
        // emitted as &str. Match both literals and constants by content.
        let string_guard = |rhs: String, guards: &mut Vec<(String, String)>| {
            let gvar = format!("{}pat_{}", self.internal_prefix, guards.len());
            guards.push((gvar.clone(), rhs));
            let binding = if mode == MatchMode::Take {
                format!("ref {gvar}")
            } else {
                gvar
            };
            if is_single_opt {
                format!("Some({binding})")
            } else {
                binding
            }
        };
        match pat {
            Pattern::Condition(_) => unreachable!("condition handled separately"),
            Pattern::Wildcard(_) => "_".to_string(),
            Pattern::Ident(n, _) => {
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
                let binding = match mode {
                    MatchMode::Take => {
                        if n == "_" || crate::checker::is_const_name(n) {
                            n.clone()
                        } else {
                            format!("mut {n}")
                        }
                    }
                    MatchMode::Read => {
                        if bound_ty.as_ref().is_some_and(|t| self.is_copy_type_ctx(t)) {
                            copy_derefs.push((n.clone(), !crate::checker::is_const_name(n)));
                        }
                        n.clone()
                    }
                    MatchMode::Mut => n.clone(),
                };
                if is_single_opt {
                    format!("Some({binding})")
                } else {
                    binding
                }
            }
            Pattern::Int(v, _) => {
                if is_single_opt {
                    format!("Some({v})")
                } else {
                    v.to_string()
                }
            }
            Pattern::Str(s, _) => string_guard(format!("{s:?}"), guards),
            Pattern::Variant {
                path,
                bindings,
                dotted_prefix,
                ..
            } => {
                if bindings.is_empty() {
                    match path.as_slice() {
                        [module, name] if self.is_external_str_const(module, name) => {
                            return string_guard(format!("{module}::{name}"), guards);
                        }
                        [name] if self.is_local_str_const(name) => {
                            return string_guard(name.clone(), guards);
                        }
                        _ => {}
                    }
                }
                let full_path = if path.len() == 1 {
                    match path[0].as_str() {
                        "Ok" | "Err" | "Some" | "None" => path[0].clone(),
                        other => {
                            if let Some(en) = &self.current_enum {
                                format!("{en}::{other}")
                            } else {
                                other.to_string()
                            }
                        }
                    }
                } else if dotted_prefix.is_some()
                    && path.len() == 2
                    && !self.enums.contains(&path[0])
                    && !self.any_types.contains(&path[0])
                    && !self.aliases.contains_key(&path[0])
                    && matches!(path[0].as_str(), "Result" | "Option")
                {
                    // In Dev, a from-import can introduce a private Rust crate
                    // with the same spelling. A dotted built-in is never that crate.
                    format!("::std::prelude::v1::{}::{}", path[0], path[1])
                } else {
                    path.join("::")
                };
                if bindings.is_empty() {
                    full_path
                } else {
                    let field_tys = self.resolve_variant_field_types(scrut_ty, path);
                    let inner: Vec<String> = bindings
                        .iter()
                        .enumerate()
                        .map(|(idx, b)| {
                            let fty = field_tys.get(idx).and_then(|t| t.as_ref());
                            self.lower_pattern_inner(b, fty, false, mode, guards, copy_derefs)
                        })
                        .collect();
                    format!("{full_path}({})", inner.join(", "))
                }
            }
        }
    }

    fn lower_expr_as_ref(&mut self, expr: &Expr) -> String {
        if self.is_smart_cast_non_copy(expr) {
            let raw = self.lower_expr_raw(expr);
            return format!("({raw}).as_ref().unwrap()");
        }
        if self.is_expr_borrowed_ref(expr) {
            return self.lower_expr(expr);
        }
        format!("&{}", self.lower_expr(expr))
    }

    fn lower_expr(&mut self, expr: &Expr) -> String {
        if let Some(target) = SmartCastTarget::from_expr(expr)
            && let Some(inner_ty) = self.lookup_smart_cast(&target)
        {
            let raw = self.lower_expr_raw(expr);
            if is_copy_type(&inner_ty) {
                return format!("(*({raw}).as_ref().unwrap())");
            }
            if self.is_behind_borrow(expr) {
                return format!("({raw}).as_ref().unwrap()");
            }
            return format!("({raw}).unwrap()");
        }
        self.lower_expr_raw(expr)
    }

    fn lower_expr_raw(&mut self, expr: &Expr) -> String {
        let prelude = self.prelude_path();
        match expr {
            Expr::Map(p, _) => {
                let pairs = p
                    .iter()
                    .map(|(k, v)| format!("({}, {})", self.lower_expr(k), self.lower_expr(v)))
                    .collect::<Vec<_>>();
                format!("std::collections::BTreeMap::from([{}])", pairs.join(","))
            }
            Expr::Format(p, _) => {
                let parts = p
                    .iter()
                    .map(|v| format!("(&{}).phos_show()", self.lower_expr(v)))
                    .collect::<Vec<_>>();
                format!("[{}].concat()", parts.join(","))
            }
            Expr::Cast(e, t) => format!("{}::from({})", t, self.lower_expr(e)),
            Expr::Int(v, _) => v.to_string(),
            Expr::WideNumber(literal, _) => self.lower_wide_literal(literal),
            Expr::Float(v, _) => {
                let s = format!("{v}");
                if s.contains('.') { s } else { format!("{s}.0") }
            }
            Expr::Embed(asset, _) => format!("include_bytes!({:?}).to_vec()", asset.path),
            Expr::Quantity { .. } => unreachable!("unit literals require dimension checking"),
            Expr::UnitNumber(n, _) => n.clone(),
            Expr::UnitWrap(name, x, _) => format!("{name}({})", self.lower_expr(x)),
            Expr::UnitRaw(x, _) => format!("({}).0", self.lower_expr(x)),
            Expr::Convert(x, n, d, _) => {
                let raw = format!("({}).0 as f64", self.lower_expr(x));
                if n == d {
                    format!("({raw})")
                } else {
                    format!("(({raw}) * {d}.0 / {n}.0)")
                }
            }
            Expr::Object { head, body, span } => {
                let result = self.lower_constructor(head, body, *span);
                self.object_result(result)
            }
            Expr::Ident(n, _) if self.task_inputs.is_some() && self.is_declared(n) => {
                self.task_inputs.as_mut().unwrap().insert(n.clone());
                format!("(*__hl_input_{n})")
            }
            Expr::Ident(n, _) if !self.is_declared(n) && self.is_local_str_const(n) => {
                format!("String::from({n})")
            }
            Expr::Str(s, _) => format!("String::from({s:?})"),
            Expr::Bool(b, _) => b.to_string(),
            Expr::Ident(n, _) if self.scopes.iter().rev().find_map(|s| s.get(n)) == Some(&true) => {
                format!("(*{n})")
            }
            Expr::Ident(n, _) if self.is_borrowed_copy_var(n) => format!("(*{n})"),
            Expr::Ident(n, _) => n.clone(),
            Expr::List(items, _) => {
                let elems: Vec<String> = items.iter().map(|i| self.lower_expr(i)).collect();
                format!("vec![{}]", elems.join(", "))
            }
            Expr::ModuleAccess { module, member, .. } => {
                if self.is_external_str_const(module, member) {
                    format!("String::from({module}::{member})")
                } else {
                    format!("{module}::{member}")
                }
            }
            Expr::Field {
                object,
                field,
                inferred_variant,
                ..
            } => {
                if let Expr::Ident(obj_name, _) = object.as_ref()
                    && (*inferred_variant || self.is_local_type_name(obj_name))
                {
                    return format!("{obj_name}::{field}");
                }
                if let Expr::ModuleAccess { module, member, .. } = object.as_ref()
                    && self.external_apis.get(module).is_some_and(|api| {
                        api.enums.contains(member)
                            || api.any_types.contains(member)
                            || api.structs.contains(member)
                            || api.empty_structs.contains(member)
                            || api.newtypes.contains(member)
                    })
                {
                    return format!("{module}::{member}::{field}");
                }
                let obj = if self.is_smart_cast_non_copy(object) {
                    format!("(({}).as_ref().unwrap())", self.lower_expr_raw(object))
                } else if let Expr::Ident(n, _) = object.as_ref()
                    && self.is_borrowed_copy_var(n)
                {
                    n.clone()
                } else {
                    self.lower_expr(object)
                };
                format!("{obj}.{field}")
            }
            Expr::Index { object, index, .. } => {
                let o = self.lower_expr(object);
                let borrow = if expr.is_slice_range() { "&" } else { "" };
                let idx = self.lower_index(index);
                format!("{borrow}({o})[{idx}]")
            }
            Expr::Range {
                start,
                end,
                inclusive,
                ..
            } => {
                let s = self.lower_expr(start);
                let e = self.lower_expr(end);
                if *inclusive {
                    format!("({s}..={e})")
                } else {
                    format!("({s}..{e})")
                }
            }
            Expr::Unary { op, expr, .. } => {
                if *op == UnaryOp::Neg
                    && let Some(kind) = self
                        .infer_expr_type(expr)
                        .as_ref()
                        .and_then(WideNumberKind::from_type)
                    && kind.signed()
                {
                    let arg = self.lower_call_arg(expr, Some(ParamPass::BorrowRead));
                    return format!("{prelude}::{}::neg_checked({arg})", kind.name());
                }
                let op_s = match op {
                    UnaryOp::Neg if matches!(expr.as_ref(), Expr::Int(..)) => "-",
                    UnaryOp::Neg => {
                        return format!("{prelude}::Arithmetic::neg({})", self.lower_expr(expr));
                    }
                    UnaryOp::Not => "!",
                };
                format!("({op_s}{})", self.lower_expr(expr))
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                if let Some(kind) = self
                    .infer_expr_type(left)
                    .as_ref()
                    .and_then(WideNumberKind::from_type)
                {
                    let method = match op {
                        BinaryOp::Add => Some("add_checked"),
                        BinaryOp::Sub => Some("sub_checked"),
                        BinaryOp::Mul => Some("mul_checked"),
                        BinaryOp::Div if kind.fractional() => Some("divide_checked"),
                        BinaryOp::FloorDiv => Some("quotient_checked"),
                        BinaryOp::Rem => Some("remainder_checked"),
                        BinaryOp::BitAnd => Some("bit_and"),
                        BinaryOp::BitOr => Some("bit_or"),
                        BinaryOp::BitXor => Some("bit_xor"),
                        _ => None,
                    };
                    if let Some(method) = method {
                        let l = self.lower_call_arg(left, Some(ParamPass::BorrowRead));
                        let r = self.lower_call_arg(right, Some(ParamPass::BorrowRead));
                        return format!("{prelude}::{}::{method}({l}, {r})", kind.name());
                    }
                    if matches!(op, BinaryOp::Shl | BinaryOp::Shr) {
                        let distance = if let Some(value) = right.wide_shift_literal_distance() {
                            format!("{value}u128")
                        } else {
                            self.lower_expr(right)
                        };
                        let operand = self.lower_call_arg(left, Some(ParamPass::BorrowRead));
                        return format!(
                            "{prelude}::{}::shift_checked({operand}, {distance}, {})",
                            kind.name(),
                            *op == BinaryOp::Shl
                        );
                    }
                    let comparison = match op {
                        BinaryOp::Eq => Some("is_eq"),
                        BinaryOp::Ne => Some("is_ne"),
                        BinaryOp::Lt => Some("is_lt"),
                        BinaryOp::Le => Some("is_le"),
                        BinaryOp::Gt => Some("is_gt"),
                        BinaryOp::Ge => Some("is_ge"),
                        _ => None,
                    };
                    if let Some(test) = comparison {
                        let l = self.lower_call_arg(left, Some(ParamPass::BorrowRead));
                        let r = self.lower_call_arg(right, Some(ParamPass::BorrowRead));
                        return format!("{prelude}::{}::compare({l}, {r}).{test}()", kind.name());
                    }
                }
                if matches!(op, BinaryOp::Eq | BinaryOp::Ne)
                    && (is_none_literal(left) || is_none_literal(right))
                {
                    let raw =
                        self.lower_expr_raw(if is_none_literal(right) { left } else { right });
                    return if *op == BinaryOp::Eq {
                        format!("({raw}).is_none()")
                    } else {
                        format!("({raw}).is_some()")
                    };
                }
                if *op == BinaryOp::In && !crate::data_types_check::is_index_guard(expr) {
                    let l = self.lower_expr(left);
                    let r = self.lower_expr(right);
                    return format!("{prelude}::PhosContains::phos_in(&({r}), &({l}))");
                }
                if *op == BinaryOp::NotIn {
                    let l = self.lower_expr(left);
                    let r = self.lower_expr(right);
                    return format!("(!{prelude}::PhosContains::phos_in(&({r}), &({l})))");
                }
                if *op == BinaryOp::Add && (self.is_str_expr(left) || self.is_str_expr(right)) {
                    let l = self.lower_expr_as_ref(left);
                    let r = self.lower_expr_as_ref(right);
                    return format!("{prelude}::str_concat({l}, {r})");
                }
                if matches!(op, BinaryOp::Eq | BinaryOp::Ne)
                    && (self.is_str_expr(left) || self.is_str_expr(right))
                {
                    let l = self.lower_expr_as_ref(left);
                    let r = self.lower_expr_as_ref(right);
                    let eq = format!("{prelude}::str_eq({l}, {r})");
                    return if *op == BinaryOp::Ne {
                        format!("(!{eq})")
                    } else {
                        eq
                    };
                }
                if matches!(op, BinaryOp::Add | BinaryOp::Sub)
                    && self
                        .infer_expr_type(left)
                        .is_some_and(|t| self.is_flag_type(&t))
                {
                    let sign = if *op == BinaryOp::Add { "+" } else { "-" };
                    return format!(
                        "({} {sign} {})",
                        self.lower_expr(left),
                        self.lower_expr(right)
                    );
                }
                let mut l = self.lower_expr(left);
                let mut r = self.lower_expr(right);
                if matches!(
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
                    if matches!(left.as_ref(), Expr::Ident(..)) {
                        l = format!("({l}).clone()");
                    }
                    if matches!(right.as_ref(), Expr::Ident(..)) {
                        r = format!("({r}).clone()");
                    }
                }
                let op_s = match op {
                    BinaryOp::Add => return format!("{prelude}::Arithmetic::add({l},{r})"),
                    BinaryOp::Sub => return format!("{prelude}::Arithmetic::sub({l},{r})"),
                    BinaryOp::Mul => return format!("{prelude}::Arithmetic::mul({l},{r})"),
                    BinaryOp::Div => {
                        let float = |e: &Expr, raw: String| match e {
                            Expr::Int(v, _) => format!("{v}.0f64"),
                            Expr::Unary {
                                op: UnaryOp::Neg,
                                expr,
                                ..
                            } if let Expr::Int(v, _) = expr.as_ref() => format!("-{v}.0f64"),
                            _ => format!("({raw}) as f64"),
                        };
                        return format!(
                            "{prelude}::divide({},{})",
                            float(left, l),
                            float(right, r)
                        );
                    }
                    BinaryOp::FloorDiv => return format!("{prelude}::Integer::quotient({l},{r})"),
                    BinaryOp::Rem => return format!("{prelude}::Integer::remainder({l},{r})"),
                    BinaryOp::Shl | BinaryOp::Shr => {
                        return format!(
                            "{prelude}::Integer::shift({l},u32::try_from({r}).unwrap_or_else(|_|{prelude}::fail(\"Ungültiger Shift-Abstand\")),{})",
                            *op == BinaryOp::Shl
                        );
                    }
                    BinaryOp::BitAnd => "&",
                    BinaryOp::BitOr => "|",
                    BinaryOp::BitXor => "^",
                    BinaryOp::In if crate::data_types_check::is_index_guard(expr) => {
                        return format!("({r}).contains(&i64::try_from({l}).unwrap_or(-1))");
                    }
                    BinaryOp::In => return format!("({r}).contains(&({l}))"),
                    BinaryOp::Eq => "==",
                    BinaryOp::Ne => "!=",
                    BinaryOp::Lt => "<",
                    BinaryOp::Le => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Ge => ">=",
                    BinaryOp::And => "&&",
                    BinaryOp::Or => "||",
                    BinaryOp::NotIn => unreachable!(),
                };
                format!("({l} {op_s} {r})")
            }
            Expr::OrElse { expr, fallback, .. } => self.lower_or_else_expr(expr, fallback),
            Expr::OrMatch {
                expr,
                err_name,
                arms,
                ..
            } => {
                let err_ty = self
                    .infer_expr_type(expr)
                    .and_then(|t| is_result_type(&t).map(|(_, e)| e.clone()));
                let e = self.lower_expr(expr);
                let mut parts = Vec::new();
                for arm in arms {
                    self.push_scope();
                    let pat =
                        self.error_pattern(&arm.pattern, err_name.as_deref(), err_ty.as_ref());
                    let rhs = match &arm.body {
                        MatchBody::Expr(ex) => self.lower_expr(ex),
                        MatchBody::Block(stmts) => self.lower_inline_block_expr(stmts),
                    };
                    self.pop_scope();
                    parts.push(format!("{pat} => {rhs}"));
                }
                let mut cases = parts.join(", ");
                if let Some(name) = err_name {
                    cases = format!("Err({name}) => match {name} {{ {cases} }}");
                }
                format!("match {e} {{ Ok(__phos_ok) => __phos_ok, {cases} }}")
            }
            Expr::Try { expr: inner, .. } => {
                let inner_ty = self.infer_expr_type(inner);
                let e = self.lower_expr(inner);
                if let Some(opt_inner) = inner_ty.as_ref().and_then(is_optional_type)
                    && self.is_behind_borrow(inner)
                {
                    if is_copy_type(opt_inner) {
                        return format!("(*(({e}).as_ref()?))");
                    }
                    return format!("(({e}).as_ref()?)");
                }
                // Rust's ? also invokes From. Constrain ordinary error payloads
                // before propagating so they obey the same rules as direct fail.
                if let Some((_, error)) = self
                    .current_fn_ret
                    .as_ref()
                    .and_then(|ret| is_result_type(&ret.ty))
                    && !self.converts_errors(error)
                {
                    let ty = self.lower_type(error);
                    return format!(
                        "({{ let __phos_result: Result<_, {ty}> = {e}; __phos_result }})?"
                    );
                }
                format!("({e})?")
            }
            Expr::Attach { expr, kind, span } => {
                if *kind == AttachKind::Pub {
                    let Some(TypeExpr::Named { path, args, .. }) = self.infer_expr_type(expr)
                    else {
                        self.error = Some(PhosError::new(
                            &self.hl_file,
                            *span,
                            "Ereignistyp für `!pub` nicht bestimmt.",
                        ));
                        return "()".into();
                    };
                    if path.len() != 1 || !args.is_empty() {
                        self.error = Some(PhosError::new(
                            &self.hl_file,
                            *span,
                            "Unerwarteter Ereignistyp für `!pub`.",
                        ));
                        return "()".into();
                    }
                    let payload = self.lower_expr(expr);
                    let event = format!("{}event", self.internal_prefix);
                    let handlers = self.event_handlers.get(&path[0]);
                    let calls = handlers
                        .into_iter()
                        .flatten()
                        .map(|name| format!("self::{name}(&{event});"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    return format!("{{ let {event} = {payload}; {calls} }}");
                }
                if expr.is_slice_range() {
                    match kind {
                        AttachKind::Mut => return format!("&mut {}", self.lower_lvalue(expr)),
                        AttachKind::Read => return self.lower_expr(expr),
                        _ => {}
                    }
                }
                if self.is_smart_cast_non_copy(expr) {
                    let raw = self.lower_expr_raw(expr);
                    return match kind {
                        AttachKind::Copy => format!("({raw}).as_ref().unwrap().clone()"),
                        AttachKind::Read => format!("({raw}).as_ref().unwrap()"),
                        AttachKind::Take => format!("({raw}).unwrap()"),
                        AttachKind::Mut => format!("({raw}).as_mut().unwrap()"),
                        AttachKind::Drop => format!("drop({raw})"),
                        AttachKind::Sub | AttachKind::Pub => unreachable!("checked event marker"),
                    };
                }
                let ident_name = match expr.as_ref() {
                    Expr::Ident(n, _) => Some(n.clone()),
                    _ => None,
                };
                let ident_mode = match expr.as_ref() {
                    Expr::Call { callee, .. }
                        if matches!(kind, AttachKind::Read | AttachKind::Mut) =>
                    {
                        match self.lookup_call_return(callee).and_then(|ret| ret.attach) {
                            Some(AttachKind::Read) => Some(VarMode::BorrowRead),
                            Some(AttachKind::Mut) => Some(VarMode::BorrowMut),
                            _ => None,
                        }
                    }
                    _ => ident_name.as_deref().map(|n| self.lookup_var_mode(n)),
                };
                let raw_or_ident =
                    if matches!(kind, AttachKind::Mut | AttachKind::Read | AttachKind::Copy)
                        && let Some(ref n) = ident_name
                    {
                        n.clone()
                    } else {
                        self.lower_expr(expr)
                    };
                match kind {
                    AttachKind::Mut => match ident_mode {
                        Some(VarMode::BorrowMut) => format!("&mut *{raw_or_ident}"),
                        _ => format!("&mut {raw_or_ident}"),
                    },
                    AttachKind::Read => match ident_mode {
                        Some(VarMode::BorrowRead | VarMode::BorrowMut) => {
                            format!("&*{raw_or_ident}")
                        }
                        _ => format!("&{raw_or_ident}"),
                    },
                    AttachKind::Take => raw_or_ident,
                    AttachKind::Copy => match ident_mode {
                        Some(VarMode::BorrowRead | VarMode::BorrowMut) => {
                            if self.is_list_expr_type(expr) {
                                format!("({raw_or_ident}).to_vec()")
                            } else {
                                format!("(*{raw_or_ident}).clone()")
                            }
                        }
                        _ => format!("({raw_or_ident}).clone()"),
                    },
                    AttachKind::Drop => format!("std::mem::drop({raw_or_ident})"),
                    AttachKind::Sub | AttachKind::Pub => unreachable!("checked event marker"),
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let result_mode = self.match_expr_result_mode(scrutinee.as_deref(), arms);
                self.lower_match_expr(scrutinee.as_deref(), arms, result_mode)
            }
            Expr::If {
                branches,
                else_body,
                span,
            } => self.lower_if_expr(branches, else_body, *span, None, false),
            Expr::Call { callee, args, .. } => self.lower_call(callee, args),
            Expr::ForeignBlock {
                lang,
                inputs,
                ret,
                code,
                start_line,
                ..
            } => self.lower_foreign_block(*lang, inputs, ret.as_ref(), code, *start_line),
        }
    }

    fn lower_foreign_block(
        &mut self,
        lang: ForeignLang,
        inputs: &[Expr],
        ret: Option<&TypeExpr>,
        code: &str,
        start_line: usize,
    ) -> String {
        match lang {
            ForeignLang::Rust => {
                let ret_sig = match ret {
                    Some(t) => format!(" -> {}", self.lower_type(t)),
                    None => String::new(),
                };
                format!("((||{ret_sig} {{ {code} }})())")
            }
            ForeignLang::C => {
                let idx = self.c_block_counter;
                self.c_block_counter += 1;
                let sym = format!(
                    "__phos_c_{}_{}_{}",
                    self.module_prefix, self.current_fn_name, idx
                );

                let mut c_params = Vec::new();
                let mut rust_ext_params = Vec::new();
                let mut pre_stmts = Vec::new();
                let mut call_args = Vec::new();
                let mut need_bytes_struct = false;

                for (pidx, inp) in inputs.iter().enumerate() {
                    let (var_name, is_mut) = match inp {
                        Expr::Ident(n, _) => (n.as_str(), false),
                        Expr::Attach {
                            expr,
                            kind: AttachKind::Mut,
                            ..
                        } => match expr.as_ref() {
                            Expr::Ident(n, _) => (n.as_str(), true),
                            _ => ("arg", true),
                        },
                        Expr::Attach { expr, .. } => match expr.as_ref() {
                            Expr::Ident(n, _) => (n.as_str(), false),
                            _ => ("arg", false),
                        },
                        _ => ("arg", false),
                    };
                    let ty = self.lookup_var_type(var_name);
                    match c_abi_kind(ty.as_ref()) {
                        CAbiKind::CStr => {
                            c_params.push(format!("const char *{var_name}"));
                            rust_ext_params.push(format!("{var_name}: *const std::ffi::c_char"));
                            let tmp = format!("__hc_str_{pidx}");
                            pre_stmts.push(format!(
                                "let {tmp} = std::ffi::CString::new({var_name}.as_str()).unwrap();"
                            ));
                            call_args.push(format!("{tmp}.as_ptr()"));
                        }
                        CAbiKind::Bytes => {
                            need_bytes_struct = true;
                            c_params.push(format!("phos_bytes_t {var_name}"));
                            rust_ext_params.push(format!("{var_name}: __PhosBytes"));
                            let ptr_expr = if is_mut {
                                format!("{var_name}.as_mut_ptr()")
                            } else {
                                format!("{var_name}.as_ptr() as *mut u8")
                            };
                            call_args.push(format!(
                                "__PhosBytes {{ data: {ptr_expr}, len: {var_name}.len() }}"
                            ));
                        }
                        CAbiKind::Scalar(c_ty, rs_ty) => {
                            c_params.push(format!("{c_ty} {var_name}"));
                            rust_ext_params.push(format!("{var_name}: {rs_ty}"));
                            call_args.push(var_name.to_string());
                        }
                    }
                }
                if c_params.is_empty() {
                    c_params.push("void".to_string());
                }
                let (c_ret, rust_ext_ret) = match ret {
                    None => ("void", ""),
                    Some(t) => match c_abi_kind(Some(t)) {
                        CAbiKind::Scalar(c_ty, rs_ty) => (
                            c_ty,
                            match rs_ty {
                                "i8" => " -> i8",
                                "i16" => " -> i16",
                                "i32" => " -> i32",
                                "i64" => " -> i64",
                                "u8" => " -> u8",
                                "u16" => " -> u16",
                                "u32" => " -> u32",
                                "u64" => " -> u64",
                                "usize" => " -> usize",
                                "f32" => " -> f32",
                                "f64" => " -> f64",
                                "bool" => " -> bool",
                                _ => "",
                            },
                        ),
                        _ => ("void", ""),
                    },
                };

                self.c_unit.functions.push(CFunction {
                    symbol: sym.clone(),
                    signature: format!("{c_ret} {sym}({})", c_params.join(", ")),
                    body: code.to_string(),
                    hl_file: self.hl_file.clone(),
                    hl_start_line: start_line,
                });

                let bytes_def = if need_bytes_struct {
                    "#[repr(C)] struct __PhosBytes { data: *mut u8, len: usize } "
                } else {
                    ""
                };
                format!(
                    "{{ {bytes_def}unsafe extern \"C\" {{ fn {sym}({}){rust_ext_ret}; }} {} unsafe {{ {sym}({}) }} }}",
                    rust_ext_params.join(", "),
                    pre_stmts.join(" "),
                    call_args.join(", ")
                )
            }
        }
    }

    fn lower_inline_block_expr(&mut self, stmts: &[Stmt]) -> String {
        let saved_out = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        let saved_line = self.rs_line;
        self.indent = 0;
        self.emit_block_as_expr_stmts(stmts);
        let inner = std::mem::replace(&mut self.out, saved_out);
        self.indent = saved_indent;
        self.rs_line = saved_line;
        format!("{{ {} }}", inner.trim())
    }

    fn lower_branch_as_ref(&mut self, expr: &Expr) -> String {
        if self.is_smart_cast_non_copy(expr) {
            let raw = self.lower_expr_raw(expr);
            return format!("({raw}).as_ref().unwrap()");
        }
        match expr {
            Expr::Attach {
                kind: AttachKind::Read,
                ..
            } => self.lower_expr(expr),
            Expr::Ident(name, _) => match self.lookup_var_mode(name) {
                VarMode::BorrowRead | VarMode::BorrowMut => format!("&*{name}"),
                VarMode::Owned => format!("&{name}"),
            },
            Expr::Field { .. } => format!("&({})", self.lower_expr(expr)),
            _ => self.lower_expr_as_ref(expr),
        }
    }

    fn lower_inline_if_branch(
        &mut self,
        stmts: &[Stmt],
        expected: Option<&TypeExpr>,
        borrow_read: bool,
    ) -> String {
        let saved_out = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        let saved_line = self.rs_line;
        self.indent = 0;
        if let Some((last, rest)) = stmts.split_last() {
            for s in rest {
                self.emit_stmt(s);
            }
            match last {
                Stmt::Expr { expr, span } => {
                    if let Expr::OrMatch {
                        expr: inner,
                        err_name,
                        arms,
                        span: om_span,
                    } = expr
                    {
                        self.emit_or_match_stmt(inner, err_name.as_deref(), arms, *om_span, "", "");
                    } else if borrow_read {
                        let e = self.lower_branch_as_ref(expr);
                        self.emit_line(*span, &e);
                    } else {
                        let e = self.lower_expr_for_expected(expr, expected);
                        self.emit_line(*span, &e);
                    }
                }
                other => self.emit_stmt(other),
            }
        }
        let inner = std::mem::replace(&mut self.out, saved_out);
        self.indent = saved_indent;
        self.rs_line = saved_line;
        format!("{{ {} }}", inner.trim())
    }

    fn lower_if_expr(
        &mut self,
        branches: &[(Expr, Vec<Stmt>)],
        else_body: &[Stmt],
        span: Span,
        expected: Option<&TypeExpr>,
        borrow_read: bool,
    ) -> String {
        let branch_expected = if borrow_read {
            None
        } else if let Some(exp) = expected {
            Some(exp.clone())
        } else {
            let has_optional_tail = branches
                .iter()
                .map(|(_, b)| b.as_slice())
                .chain(std::iter::once(else_body))
                .any(|b| match b.last() {
                    Some(Stmt::Expr { expr, .. }) => {
                        is_none_literal(expr)
                            || self
                                .infer_expr_type(expr)
                                .is_some_and(|t| is_optional_type(&t).is_some())
                    }
                    _ => false,
                });
            if has_optional_tail {
                self.infer_if_expr_type(branches, else_body, span)
            } else {
                None
            }
        };

        let mut out = String::new();
        let mut negated_none_targets = Vec::new();
        for (idx, (cond, body)) in branches.iter().enumerate() {
            let kw = if idx == 0 { "if" } else { " else if" };
            self.push_scope();
            for t in &negated_none_targets {
                if let Some(raw_ty) = self.lookup_target_raw_type(t)
                    && let Some(inner) = is_optional_type(&raw_ty)
                {
                    self.add_smart_cast(t.clone(), inner.clone());
                }
            }
            let c = self.lower_expr(cond);
            for t in extract_not_none_targets(cond) {
                if let Some(raw_ty) = self.lookup_target_raw_type(&t)
                    && let Some(inner) = is_optional_type(&raw_ty)
                {
                    self.add_smart_cast(t, inner.clone());
                }
            }
            let b = self.lower_inline_if_branch(body, branch_expected.as_ref(), borrow_read);
            self.pop_scope();
            out.push_str(&format!("{kw} {c} {b}"));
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
        let eb = self.lower_inline_if_branch(else_body, branch_expected.as_ref(), borrow_read);
        self.pop_scope();
        out.push_str(&format!(" else {eb}"));
        out
    }

    fn lower_call(&mut self, callee: &Expr, args: &[CallArg]) -> String {
        if let Some(call) = self.structural_call(callee, args) {
            return call;
        }
        let prelude = self.prelude_path();
        if let Some(ty) = self.constructor_type(callee) {
            let path = self.lower_type(&ty);
            let result = self.construct(&path, args, &[], callee.span());
            return self.object_result(result);
        }
        if let Expr::Ident(name, _) = callee {
            // These names cannot be spelled by a source identifier.
            if name == "#assert" {
                let value = self.lower_expr(&args[0].value);
                let line = callee.span().line;
                let assertion = self
                    .source_map
                    .sources
                    .get(&self.hl_file)
                    .and_then(|source| source.lines().nth(line.saturating_sub(1)))
                    .unwrap_or("assert")
                    .trim();
                let location = format!("{}:{line}: {assertion} fehlgeschlagen", self.hl_file);
                let record_failure = if self.current_timed_test {
                    "if !condition { __PhosTestClockRef.finish(); } "
                } else {
                    ""
                };
                return format!(
                    "assert!({{ let condition: bool = {value}; {record_failure}condition }}, \"{{}}\", {location:?})"
                );
            }
            if name == "#stdout" && args.is_empty() {
                return r#"{ std::io::Write::flush(&mut std::io::stdout()).unwrap(); std::fs::read_to_string(std::env::var_os("PHOS_TEST_STDOUT").unwrap()).unwrap() }"#.into();
            }
            if name == "print" {
                let parts: Vec<String> = args
                    .iter()
                    .map(|a| {
                        if matches!(a.value, Expr::Convert(..)) {
                            format!(r#"format!("{{:?}}", {})"#, self.lower_expr(&a.value))
                        } else {
                            format!("({}).phos_show()", self.lower_expr_as_ref(&a.value))
                        }
                    })
                    .collect();
                return format!("{prelude}::print_line(&[{}])", parts.join(", "));
            }
            if name == "len" && args.len() == 1 {
                let a = self.lower_expr(&args[0].value);
                return format!("{prelude}::len(&{a})");
            }
            if self.empty_structs.contains(name) && args.is_empty() {
                return name.clone();
            }
            if self.newtypes.contains(name) {
                return self.emit_newtype_lit(name, args, self.readonly_newtypes.contains(name));
            }
            if self.structs.contains(name) {
                let fnames = self.field_names.get(name).cloned();
                return self.emit_struct_lit(name, args, fnames.as_deref());
            }
        }

        if let Some((mod_name, item_name)) = callee.module_member() {
            if self
                .external_apis
                .get(mod_name)
                .is_some_and(|api| api.empty_structs.contains(item_name))
                && args.is_empty()
            {
                return format!("{mod_name}::{item_name}");
            }
            if self
                .external_apis
                .get(mod_name)
                .is_some_and(|api| api.newtypes.contains(item_name))
            {
                let full = format!("{mod_name}::{item_name}");
                let readonly = self
                    .external_apis
                    .get(mod_name)
                    .is_some_and(|api| api.readonly_newtypes.contains(item_name));
                return self.emit_newtype_lit(&full, args, readonly);
            }
            if self
                .external_apis
                .get(mod_name)
                .is_some_and(|api| api.structs.contains(item_name))
            {
                let fnames = self
                    .external_apis
                    .get(mod_name)
                    .and_then(|api| api.field_names.get(item_name))
                    .cloned();
                let full = format!("{mod_name}::{item_name}");
                return self.emit_struct_lit(&full, args, fnames.as_deref());
            }
        }

        // Built-in `list.append(item)` lowers to Rust `Vec::push(item)`
        if let Expr::Field { object, field, .. } = callee
            && field == "append"
            && args.len() == 1
            && !self.method_params.contains_key("append")
        {
            let obj_str = self.lower_expr(object);
            let arg_str = self.lower_expr(&args[0].value);
            return format!("{obj_str}.push({arg_str})");
        }

        if let Some(named) = args.iter().find(|arg| arg.name.is_some()) {
            self.error.get_or_insert_with(|| {
                PhosError::new(
                    &self.hl_file,
                    named.span,
                    "Benannte Felder erfordern einen bekannten Objekttyp.",
                )
            });
        }

        let callback_ty = match callee {
            Expr::Field { object, .. } if self.indirect_receiver(object).is_some() => {
                self.receiver_type(callee)
            }
            _ => self.infer_expr_type(callee),
        };
        let callback = callback_ty.and_then(|t| match t {
            TypeExpr::Named { path, .. } => self.aliases.get(&path.join("::")).cloned(),
            _ => Some(t),
        });
        let is_pointer = matches!(callback, Some(TypeExpr::FnType { .. }));
        let expected_passes = if let Some(TypeExpr::FnType { params, .. }) = callback {
            Some(
                params
                    .iter()
                    .map(|t| {
                        if is_copy_type(t) {
                            ParamPass::Value
                        } else {
                            ParamPass::BorrowRead
                        }
                    })
                    .collect(),
            )
        } else if let Expr::Field { object, field, .. } = callee
            && let Some(owner) = self.infer_expr_type(object)
            && let Some(params) = self
                .shapes
                .get(&self.lower_type(&owner))
                .and_then(|s| s.methods.get(field))
            // A consumer alias can make a foreign shape appear to match.
            && self.indirect_receiver(object).is_none()
        {
            Some(
                params
                    .iter()
                    .filter(|p| !p.is_self)
                    .map(|p| param_pass_mode_ctx(p, &self.type_info, &self.dep_type_infos))
                    .collect(),
            )
        } else {
            self.lookup_callee_passes(callee).map(|s| s.to_vec())
        };
        let expected_types = self.lookup_fn_param_types(callee).map(<[_]>::to_vec);
        let generics = self.lookup_fn_generics(callee).unwrap_or_default().to_vec();
        let mut rendered_args: Vec<String> = args
            .iter()
            .enumerate()
            .map(|(idx, arg)| {
                let pass = expected_passes
                    .as_deref()
                    .and_then(|ps| ps.get(idx))
                    .copied();
                let expected_ty = expected_types
                    .as_ref()
                    .and_then(|types| types.get(idx))
                    .and_then(Option::as_ref);
                if let Some(adapter) =
                    self.borrowed_list_callback_arg(&arg.value, expected_ty, &generics)
                {
                    adapter
                } else {
                    self.lower_call_arg(&arg.value, pass)
                }
            })
            .collect();

        self.add_witnesses(callee, args, &mut rendered_args);
        let mut callee_str = self.lower_expr(callee);
        if is_pointer {
            callee_str = format!("({callee_str})");
        }
        format!("{callee_str}({})", rendered_args.join(", "))
    }

    fn emit_newtype_lit(&mut self, type_path: &str, args: &[CallArg], readonly: bool) -> String {
        let v = if let Some(arg) = args.first() {
            self.lower_expr(&arg.value)
        } else {
            "Default::default()".to_string()
        };
        if readonly {
            format!("{type_path}::{REFINED_NEWTYPE_CTOR}({v})")
        } else {
            format!("{type_path} {{ value: {v} }}")
        }
    }

    fn emit_struct_lit(
        &mut self,
        struct_path: &str,
        args: &[CallArg],
        field_names: Option<&[String]>,
    ) -> String {
        let fields: Vec<String> = args
            .iter()
            .enumerate()
            .map(|(idx, a)| {
                let v = self.lower_expr(&a.value);
                if let Some(fname) = &a.name {
                    format!("{fname}: {v}")
                } else if let Some(fname) = field_names.and_then(|fs| fs.get(idx)) {
                    format!("{fname}: {v}")
                } else {
                    v
                }
            })
            .collect();
        format!("{struct_path} {{ {} }}", fields.join(", "))
    }

    fn lookup_fn_param_types(&self, callee: &Expr) -> Option<&[Option<TypeExpr>]> {
        if let Some((module, member)) = callee.module_member()
            && let Some(api) = self.external_apis.get(module)
        {
            return api.fn_param_types.get(member).map(Vec::as_slice);
        }
        if let Expr::Ident(name, _) = callee
            && !self.scopes.iter().any(|scope| scope.contains_key(name))
        {
            return self.fn_param_types.get(name).map(Vec::as_slice);
        }
        None
    }

    fn lookup_fn_generics(&self, callee: &Expr) -> Option<&[String]> {
        if let Some((module, member)) = callee.module_member()
            && let Some(api) = self.external_apis.get(module)
        {
            return api.fn_generics.get(member).map(Vec::as_slice);
        }
        if let Expr::Ident(name, _) = callee
            && !self.scopes.iter().any(|scope| scope.contains_key(name))
        {
            return self.fn_generics.get(name).map(Vec::as_slice);
        }
        None
    }

    /// The ABI of a generic function pointer receives `&Item`. If Item
    /// is an owned list, that becomes `&Vec<T>`, whereas an ordinary
    /// borrowed List/Slice parameter receives `&[T]`. Adapt a statically
    /// known function item once at the argument boundary. A noncapturing
    /// closure coerces to the existing Rust function pointer; ordinary
    /// Rust argument coercion provides the slice view without allocation.
    /// No adapter is needed for a forwarded callback pointer.
    fn borrowed_list_callback_arg(
        &mut self,
        arg: &Expr,
        expected: Option<&TypeExpr>,
        generics: &[String],
    ) -> Option<String> {
        let expected = match expected? {
            TypeExpr::Named { path, .. } => self.aliases.get(&path.join("::"))?,
            ty => ty,
        };
        let TypeExpr::FnType { params, .. } = expected else {
            return None;
        };
        let types = self.lookup_fn_param_types(arg)?;
        let passes = self.lookup_callee_passes(arg)?;
        if types.len() != params.len() || passes.len() != params.len() {
            return None;
        }
        let needs_view: Vec<bool> = types.iter().zip(passes).zip(params).map(|((ty, pass), expected)| {
            *pass == ParamPass::BorrowRead
                && matches!(expected, TypeExpr::Named { path, args, .. }
                    if matches!(path.as_slice(), [name] if generics.iter().any(|g| g.split(": ").next() == Some(name.as_str())))
                        && args.is_empty())
                && matches!(ty, Some(TypeExpr::Named { path, args, .. })
                    if matches!(path.as_slice(), [name] if matches!(name.as_str(), "List" | "list" | "Slice"))
                        && args.len() == 1)
        }).collect();
        if !needs_view.iter().any(|needed| *needed) {
            return None;
        }
        let function = self.lower_expr(arg);
        let mut parameters = Vec::new();
        let mut arguments = Vec::new();
        for (index, needs_view) in needs_view.into_iter().enumerate() {
            let mut name = format!("__phos_callback_{index}");
            // Do not shadow the statically resolved item inside the closure.
            while function.split("::").any(|part| part == name) {
                name.push('_');
            }
            if needs_view {
                // Require the owned list representation explicitly: no other
                // type implementing Deref to a slice can acquire this ABI.
                parameters.push(format!("{name}: &Vec<_>"));
                arguments.push(format!("{name}.as_slice()"));
            } else {
                parameters.push(name.clone());
                arguments.push(name.clone());
            }
        }
        Some(format!(
            "|{}| {function}({})",
            parameters.join(", "),
            arguments.join(", ")
        ))
    }

    fn lookup_callee_passes(&self, callee: &Expr) -> Option<&[ParamPass]> {
        if let Expr::Field {
            object,
            field,
            inferred_variant,
            ..
        } = callee
        {
            if *inferred_variant {
                return None;
            }
            if let Expr::Ident(ty_name, _) = object.as_ref()
                && !self.is_declared(ty_name)
                && let Some(ps) = self.type_fn_params.get(&(ty_name.clone(), field.clone()))
            {
                return Some(ps.as_slice());
            }
            if let Expr::ModuleAccess { module, member, .. } = object.as_ref()
                && let Some(api) = self.external_apis.get(module)
                && let Some(ps) = api.type_fn_params.get(&(member.clone(), field.clone()))
            {
                return Some(ps.as_slice());
            }
            if let Some((api, _, owner)) = self.indirect_receiver(object) {
                let sig = api.typed_methods.get(&(owner, field.clone()))?;
                return (sig.self_mode != SelfMode::None).then_some(sig.params.as_slice());
            }
            if let Some(sig) = self.receiver_method(object, field)
                && sig.self_mode != SelfMode::None
            {
                return Some(&sig.params);
            }
        }
        if let Some((m, field)) = callee.module_member()
            && let Some(api) = self.external_apis.get(m)
            && let Some(ps) = api.fn_params.get(field)
        {
            return Some(ps.as_slice());
        }
        match callee {
            Expr::Ident(name, _) => self.fn_params.get(name).map(|v| v.as_slice()),
            Expr::Field { field, .. } => self.method_params.get(field).map(|v| v.as_slice()),
            _ => None,
        }
    }

    fn if_expr_is_borrow_read(
        &self,
        branches: &[(Expr, Vec<Stmt>)],
        else_body: &[Stmt],
        inferred: Option<&TypeExpr>,
    ) -> bool {
        let Some(ty) = inferred else {
            return false;
        };
        if is_copy_type(ty) || is_type_copy(ty, &self.type_info, &self.dep_type_infos) {
            return false;
        }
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
            let borrowable = match expr {
                Expr::Attach {
                    kind: AttachKind::Read,
                    ..
                } => true,
                Expr::Ident(n, _) if n != "None" => self.is_declared(n),
                Expr::Field { .. } => true,
                _ => false,
            };
            if !borrowable {
                return false;
            }
            saw_value = true;
        }
        saw_value
    }

    fn lower_binding_rhs(
        &mut self,
        value: &Expr,
        inferred: Option<&TypeExpr>,
    ) -> (String, VarMode) {
        if value.is_slice_range() {
            return (self.lower_expr(value), VarMode::BorrowRead);
        }
        if inferred.is_some_and(TypeExpr::is_slice) && matches!(value, Expr::List(..)) {
            return (format!("&{}", self.lower_expr(value)), VarMode::BorrowRead);
        }
        match value {
            Expr::Attach {
                kind: AttachKind::Read,
                ..
            } => (self.lower_expr(value), VarMode::BorrowRead),
            Expr::Attach {
                kind: AttachKind::Mut,
                ..
            } => (self.lower_expr(value), VarMode::BorrowMut),
            Expr::Attach {
                kind: AttachKind::Take | AttachKind::Copy,
                ..
            } => (self.lower_expr(value), VarMode::Owned),
            Expr::Ident(src, _) if src != "None" => {
                let is_prim = inferred.is_some_and(|t| {
                    is_copy_type(t) || is_type_copy(t, &self.type_info, &self.dep_type_infos)
                });
                if is_prim {
                    let src_mode = self.lookup_var_mode(src);
                    match src_mode {
                        VarMode::BorrowRead | VarMode::BorrowMut => {
                            (format!("*{src}"), VarMode::Owned)
                        }
                        VarMode::Owned => (src.clone(), VarMode::Owned),
                    }
                } else {
                    let src_mode = self.lookup_var_mode(src);
                    match src_mode {
                        VarMode::BorrowRead | VarMode::BorrowMut => {
                            (format!("&*{src}"), VarMode::BorrowRead)
                        }
                        VarMode::Owned => (format!("&{src}"), VarMode::BorrowRead),
                    }
                }
            }
            Expr::Field { .. } => {
                let raw = self.lower_expr(value);
                if inferred.is_some_and(|t| {
                    !is_copy_type(t) && !is_type_copy(t, &self.type_info, &self.dep_type_infos)
                }) {
                    (format!("&{raw}"), VarMode::BorrowRead)
                } else {
                    (raw, VarMode::Owned)
                }
            }
            Expr::Call { callee, .. } => {
                let mode = match self.lookup_call_return(callee).and_then(|r| r.attach) {
                    Some(AttachKind::Read) => VarMode::BorrowRead,
                    Some(AttachKind::Mut) => VarMode::BorrowMut,
                    _ => VarMode::Owned,
                };
                (self.lower_expr(value), mode)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let mode = self.match_expr_result_mode(scrutinee.as_deref(), arms);
                let code = self.lower_match_expr(scrutinee.as_deref(), arms, mode);
                (code, mode)
            }
            Expr::If {
                branches,
                else_body,
                span,
            } => {
                let is_prim = inferred.is_some_and(|t| {
                    is_copy_type(t) || is_type_copy(t, &self.type_info, &self.dep_type_infos)
                });
                if !is_prim && self.if_expr_is_borrow_read(branches, else_body, inferred) {
                    (
                        self.lower_if_expr(branches, else_body, *span, None, true),
                        VarMode::BorrowRead,
                    )
                } else {
                    (
                        self.lower_if_expr(branches, else_body, *span, inferred, false),
                        VarMode::Owned,
                    )
                }
            }
            _ => (self.lower_expr(value), VarMode::Owned),
        }
    }

    fn lower_call_arg(&mut self, expr: &Expr, expected: Option<ParamPass>) -> String {
        if let Expr::Attach { kind, .. } = expr {
            let lowered = self.lower_expr(expr);
            if *kind == AttachKind::Copy && expected == Some(ParamPass::BorrowRead) {
                return format!("&({lowered})");
            }
            return lowered;
        }
        if expected == Some(ParamPass::BorrowRead)
            && (self.is_smart_cast_non_copy(expr) || self.is_expr_borrowed_ref(expr))
        {
            return self.lower_expr_as_ref(expr);
        }
        if let Expr::Match {
            scrutinee, arms, ..
        } = expr
        {
            match expected {
                Some(ParamPass::BorrowMut) => {
                    return self.lower_match_expr(scrutinee.as_deref(), arms, VarMode::BorrowMut);
                }
                Some(ParamPass::OwnedMove | ParamPass::Value) => {
                    return self.lower_match_expr(scrutinee.as_deref(), arms, VarMode::Owned);
                }
                _ => {}
            }
        }
        if expected == Some(ParamPass::BorrowRead)
            && let Expr::Ident(n, _) = expr
            && matches!(
                self.lookup_var_mode(n),
                VarMode::BorrowRead | VarMode::BorrowMut
            )
        {
            return format!("&*{n}");
        }
        let raw = self.lower_expr(expr);
        if expected == Some(ParamPass::BorrowRead) && expr.is_slice_range() {
            return raw;
        }
        match expected {
            Some(ParamPass::BorrowRead) => {
                if let Expr::Call { callee, .. } = expr
                    && matches!(
                        self.lookup_call_return(callee).and_then(|r| r.attach),
                        Some(AttachKind::Read | AttachKind::Mut)
                    )
                {
                    return format!("&*({raw})");
                }
                format!("&{raw}")
            }
            Some(ParamPass::BorrowMut) => {
                if let Expr::Call { callee, .. } = expr
                    && self.lookup_call_return(callee).and_then(|r| r.attach)
                        == Some(AttachKind::Mut)
                {
                    return raw;
                }
                format!("&mut {raw}")
            }
            Some(ParamPass::OwnedMove) | Some(ParamPass::Value) | None => raw,
        }
    }
}

fn expr_root_ident(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Ident(n, _) => Some(n.as_str()),
        Expr::Field { object, .. } | Expr::Index { object, .. } => expr_root_ident(object),
        _ => None,
    }
}

fn format_copy_derefs(copy_derefs: &[(String, bool)]) -> String {
    let mut out = String::new();
    for (name, is_mut) in copy_derefs {
        let kw = if *is_mut { "mut " } else { "" };
        out.push_str(&format!("let {kw}{name} = *{name}; "));
    }
    out
}
fn lower_any_preset_expr(expr: &Expr) -> String {
    match expr {
        Expr::Ident(name, _) => format!("Self::{name}.0"),
        Expr::Binary {
            op: BinaryOp::Add,
            left,
            right,
            ..
        } => format!(
            "({} | {})",
            lower_any_preset_expr(left),
            lower_any_preset_expr(right)
        ),
        Expr::Binary {
            op: BinaryOp::Sub,
            left,
            right,
            ..
        } => format!(
            "({} & !{})",
            lower_any_preset_expr(left),
            lower_any_preset_expr(right)
        ),
        _ => "0u64".to_string(),
    }
}

enum CAbiKind {
    CStr,
    Bytes,
    Scalar(&'static str, &'static str),
}

fn c_abi_kind(ty: Option<&TypeExpr>) -> CAbiKind {
    let Some(TypeExpr::Named { path, args, .. }) = ty else {
        return CAbiKind::Scalar("int64_t", "i64");
    };
    if path.len() == 1 {
        if path[0] == "List" && args.len() == 1 {
            return CAbiKind::Bytes;
        }
        if args.is_empty() {
            return match path[0].to_ascii_lowercase().as_str() {
                "str" => CAbiKind::CStr,
                "int" | "i64" => CAbiKind::Scalar("int64_t", "i64"),
                "i8" => CAbiKind::Scalar("int8_t", "i8"),
                "i16" => CAbiKind::Scalar("int16_t", "i16"),
                "i32" => CAbiKind::Scalar("int32_t", "i32"),
                "u8" => CAbiKind::Scalar("uint8_t", "u8"),
                "u16" => CAbiKind::Scalar("uint16_t", "u16"),
                "u32" => CAbiKind::Scalar("uint32_t", "u32"),
                "u64" => CAbiKind::Scalar("uint64_t", "u64"),
                "usize" => CAbiKind::Scalar("size_t", "usize"),
                "f32" => CAbiKind::Scalar("float", "f32"),
                "float" | "f64" => CAbiKind::Scalar("double", "f64"),
                "bool" => CAbiKind::Scalar("bool", "bool"),
                "none" => CAbiKind::Scalar("void", "()"),
                _ => CAbiKind::Scalar("int64_t", "i64"),
            };
        }
    }
    CAbiKind::Scalar("int64_t", "i64")
}

fn collect_rs_externs(stmts: &[Stmt], out: &mut Vec<(String, Span)>) {
    for s in stmts {
        match s {
            Stmt::Extern { path, span, .. } if path.ends_with(".rs") => {
                out.push((path.clone(), *span));
            }
            Stmt::ComptimeIf { .. } => unreachable!("comptime before codegen"),
            Stmt::If {
                branches,
                else_body,
                ..
            } => {
                for (_, b) in branches {
                    collect_rs_externs(b, out);
                }
                if let Some(eb) = else_body {
                    collect_rs_externs(eb, out);
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } => collect_rs_externs(body, out),
            _ => {}
        }
    }
}

fn fs_canonical_or_join(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn format_generics(generics: &[String]) -> String {
    if generics.is_empty() {
        String::new()
    } else {
        format!("<{}>", generics.join(", "))
    }
}

pub fn param_pass_mode(p: &Param) -> ParamPass {
    param_pass_mode_ctx(p, &ModuleTypeInfo::default(), &HashMap::new())
}

fn is_copy_type(t: &TypeExpr) -> bool {
    is_primitive_copy_type(t) || is_type_copy(t, &ModuleTypeInfo::default(), &HashMap::new())
}
pub fn param_pass_mode_ctx(
    p: &Param,
    local: &ModuleTypeInfo,
    deps: &HashMap<String, ModuleTypeInfo>,
) -> ParamPass {
    if let Some(TypeExpr::FnType { .. }) = &p.ty {
        return ParamPass::Value;
    }
    match p.attach {
        Some(AttachKind::Mut) => ParamPass::BorrowMut,
        Some(AttachKind::Take) => ParamPass::OwnedMove,
        Some(AttachKind::Copy) => ParamPass::Value,
        Some(AttachKind::Read | AttachKind::Sub) => ParamPass::BorrowRead,
        _ => {
            if let Some(ty) = &p.ty
                && (is_primitive_copy_type(ty)
                    || is_type_copy(ty, local, deps)
                    || matches!(ty, TypeExpr::Named { path, args, .. } if path.len() == 1 && args.is_empty() && is_builtin_copy_type_name(&path[0])))
            {
                ParamPass::Value
            } else {
                ParamPass::BorrowRead
            }
        }
    }
}

fn alias_pass(p: &Param, aliases: &HashMap<String, TypeExpr>) -> ParamPass {
    if p.attach.is_none()
        && matches!(&p.ty, Some(TypeExpr::Named { path, .. }) if aliases.contains_key(&path.join("::")))
    {
        ParamPass::Value
    } else {
        param_pass_mode(p)
    }
}

fn is_str_type(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { path, args, .. } if path.len() == 1 && args.is_empty() && path[0].eq_ignore_ascii_case("str"))
}

fn infer_const_type(
    expr: &Expr,
    local_consts: &HashMap<String, TypeExpr>,
    external_apis: &HashMap<String, ModuleApi>,
) -> Option<TypeExpr> {
    let sp = expr.span();
    let named = |name: &str| TypeExpr::Named {
        path: vec![name.to_string()],
        args: vec![],
        span: sp,
    };
    match expr {
        Expr::Int(_, _) => Some(named("int")),
        Expr::Float(_, _) => Some(named("f64")),
        Expr::Str(_, _) => Some(named("str")),
        Expr::Bool(_, _) => Some(named("bool")),
        Expr::Ident(n, _) => local_consts.get(n).cloned(),
        Expr::ModuleAccess { module, member, .. } => external_apis
            .get(module)
            .and_then(|api| api.type_info.const_types.get(member).cloned()),
        Expr::Unary { op, expr, .. } => match op {
            UnaryOp::Not => Some(named("bool")),
            UnaryOp::Neg => infer_const_type(expr, local_consts, external_apis),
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
            | BinaryOp::And
            | BinaryOp::Or => Some(named("bool")),
            _ => {
                let lt = infer_const_type(left, local_consts, external_apis);
                let rt = infer_const_type(right, local_consts, external_apis);
                if lt.as_ref().is_some_and(is_str_type) || rt.as_ref().is_some_and(is_str_type) {
                    Some(named("str"))
                } else if matches!(&lt, Some(TypeExpr::Named { path, .. }) if path.len() == 1 && path[0] == "f64")
                    || matches!(&rt, Some(TypeExpr::Named { path, .. }) if path.len() == 1 && path[0] == "f64")
                {
                    Some(named("f64"))
                } else {
                    lt.or(rt)
                }
            }
        },
        _ => None,
    }
}

fn eval_const_str(
    expr: &Expr,
    local_strs: &HashMap<String, String>,
    external_apis: &HashMap<String, ModuleApi>,
) -> Option<String> {
    match expr {
        Expr::Str(s, _) => Some(s.clone()),
        Expr::Ident(n, _) => local_strs.get(n).cloned(),
        Expr::ModuleAccess { module, member, .. } => external_apis
            .get(module)
            .and_then(|api| api.const_str_values.get(member).cloned()),
        Expr::Binary {
            op: BinaryOp::Add,
            left,
            right,
            ..
        } => {
            let l = eval_const_str(left, local_strs, external_apis)?;
            let r = eval_const_str(right, local_strs, external_apis)?;
            Some(format!("{l}{r}"))
        }
        _ => None,
    }
}
