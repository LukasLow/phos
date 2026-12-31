use super::*;

#[derive(Debug, Clone)]
pub struct ReturnType {
    pub ty: TypeExpr,
    pub attach: Option<AttachKind>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignLang {
    Rust,
    C,
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    /// Optional type receiver for `def User.is_pro(self, ...)` or `def lib2:Button.bbb(self, ...)`.
    /// Also used for type functions without `self`, e.g. `def File.open(path Str)`.
    pub receiver: Option<Vec<String>>,
    pub name: String,
    pub name_span: Span,
    pub foreign: Option<ForeignLang>,
    pub generics: Vec<String>,
    pub params: Vec<Param>,
    pub ret: Option<ReturnType>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

impl FnDecl {
    pub fn has_self(&self) -> bool {
        self.params.first().is_some_and(|p| p.is_self)
    }
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    /// Exact declaration-name token, present only for parsed parameters.
    /// Synthetic signatures have no source declaration.
    pub name_span: Option<Span>,
    pub is_self: bool,
    pub ty: Option<TypeExpr>,
    pub attach: Option<AttachKind>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachKind {
    Read,
    Mut,
    Take,
    Copy,
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfMode {
    None,
    Read,
    Mut,
    Take,
}

impl Param {
    pub fn self_mode(&self) -> SelfMode {
        if !self.is_self {
            return SelfMode::None;
        }
        match self.attach {
            Some(AttachKind::Mut) => SelfMode::Mut,
            Some(AttachKind::Take) => SelfMode::Take,
            _ => SelfMode::Read,
        }
    }
}
