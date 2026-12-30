use super::*;

#[derive(Debug, Clone)]
pub enum Item {
    Const(ConstDecl),
    Alias(String, TypeExpr),
    Unit(UnitDecl),
    TypeAll(TypeAllDecl),
    TypeOne(TypeOneDecl),
    TypeAny(TypeAnyDecl),
    TypeNewtype(TypeNewtypeDecl),
    Fn(FnDecl),
}

#[derive(Debug, Clone)]
pub struct ConstDecl {
    pub name: String,
    pub name_span: Span,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UnitDecl {
    pub name: String,
    pub factors: Vec<(String, i32)>,
    pub scales: Vec<Scale>,
    pub repr: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Scale {
    pub name: String,
    pub symbol: String,
    pub num: u128,
    pub den: u128,
}

#[derive(Debug, Clone)]
pub struct TypeAllDecl {
    pub name: String,
    pub name_span: Span,
    pub generics: Vec<String>,
    /// True for an empty signal type `type Shutdown all` without `:` or fields.
    pub is_empty: bool,
    pub fields: Vec<FieldDecl>,
    pub where_clauses: Vec<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub default: Option<Expr>,
    pub name: String,
    pub ty: TypeExpr,
    pub attach: Option<AttachKind>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeOneDecl {
    pub from_errors: Vec<FromErrorDecl>,
    pub name: String,
    pub name_span: Span,
    pub generics: Vec<String>,
    pub variants: Vec<EnumVariant>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FromErrorDecl {
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumVariant {
    pub name: String,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeAnyDecl {
    pub name: String,
    pub flags: Vec<AnyFlag>,
    pub presets: Vec<AnyPreset>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct AnyFlag {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct AnyPreset {
    pub name: String,
    pub expr: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeNewtypeDecl {
    pub name: String,
    pub base: TypeExpr,
    pub where_clause: Option<Expr>,
    pub span: Span,
}
