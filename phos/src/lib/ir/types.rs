use crate::ast::*;
use std::collections::{HashMap, HashSet};

/// Canonical identity of a user-defined type: `(defining_module, type_name)`.
pub type CanonicalTypeId = (String, String);

/// Function parameter + return signature used for type inference.
#[derive(Debug, Clone)]
pub struct FnSigInfo {
    pub generics: Vec<String>,
    pub params: Vec<(String, Option<TypeExpr>)>,
    pub ret: Option<TypeExpr>,
}

#[derive(Debug, Clone)]
pub enum TypeKindInfo {
    All {
        is_empty: bool,
        fields: Vec<(String, TypeExpr)>,
        where_clauses: Vec<Expr>,
    },
    One {
        variants: Vec<(String, Vec<(String, TypeExpr)>)>,
    },
    Any {
        flag_bits: HashMap<String, u64>,
    },
    Newtype {
        base: TypeExpr,
        where_clause: Option<Expr>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MethodOrigin {
    Inherent { defining_mod: String },
    Extension { ext_mod: String, trait_name: String },
}

#[derive(Debug, Clone)]
pub struct MethodEntry {
    pub origin: MethodOrigin,
    pub has_self: bool,
    pub self_mode: SelfMode,
    pub params: Vec<(String, Option<TypeExpr>, Option<AttachKind>)>,
    pub ret: Option<TypeExpr>,
}

#[derive(Debug, Clone, Default)]
pub struct ModuleTypeInfo {
    pub mod_name: String,
    pub const_types: HashMap<String, TypeExpr>,
    pub zero_constants: HashSet<String>,
    pub fractional_constants: HashMap<String, WideLiteral>,
    /// Numeric literals without a declared type, including their original decimal digits.
    pub untyped_numbers: HashMap<String, UntypedNumber>,
    pub defined_types: HashMap<String, TypeKindInfo>,
    pub copy_types: HashSet<String>,
    /// Local symbol alias -> `(source_module, symbol_name)` from `from ... import ...`
    pub imported_symbols: HashMap<String, (String, String)>,
    pub inherent_methods: HashMap<String, HashMap<String, MethodEntry>>,
    pub extension_methods: HashMap<CanonicalTypeId, HashMap<String, MethodEntry>>,
    pub transitive_extensions: HashMap<CanonicalTypeId, HashMap<String, MethodEntry>>,
    pub fn_sigs: HashMap<String, FnSigInfo>,
    pub pure_fns: HashMap<String, FnDecl>,
    pub has_own_extensions: bool,
}
