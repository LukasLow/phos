use super::*;

#[derive(Debug, Clone)]
pub struct TopComptimeIf {
    pub branches: Vec<(Expr, TopBlock)>,
    pub else_body: Option<TopBlock>,
    pub span: Span,
}
pub type TopBlock = Program;
#[derive(Debug, Clone, Default)]
pub struct Program {
    pub contracts: std::collections::BTreeMap<String, Vec<FnDecl>>,
    pub(crate) requirements: crate::requirements::Functions,
    pub module_docs: Option<crate::api::ModuleDocs>,
    pub apis: Vec<crate::api::Contract>,
    pub tests: Vec<crate::api::Test>,
    pub origins: std::collections::HashMap<usize, String>,
    pub constants: std::collections::HashMap<String, Expr>,
    pub comptime_ifs: Vec<TopComptimeIf>,
    /// Names retained for diagnostics after compile-time constants are folded.
    pub(crate) build_modules: std::collections::HashSet<String>,
    pub imports: Vec<ImportDecl>,
    pub from_imports: Vec<FromImportDecl>,
    // Only populated for symbol imports whose short key is ambiguous or shadowed.
    pub(crate) symbol_origins: std::collections::HashMap<String, String>,
    pub items: Vec<Item>,
}

impl Program {
    /// The local static subscriber order is part of the module's semantics.
    /// Comptime-selected declarations are appended after evaluation, so retain
    /// the original source order without hashing source line numbers.
    pub(crate) fn event_subscribers(&self) -> Vec<(&str, &str)> {
        let mut events = Vec::new();
        for item in &self.items {
            if let Item::Fn(f) = item
                && f.params.len() == 1
                && f.params[0].attach == Some(AttachKind::Sub)
                && let Some(TypeExpr::Named { path, args, .. }) = &f.params[0].ty
                && path.len() == 1
                && args.is_empty()
            {
                events.push((
                    f.name_span.line,
                    f.name_span.col_start,
                    path[0].as_str(),
                    f.name.as_str(),
                ));
            }
        }
        events.sort();
        events
            .into_iter()
            .map(|(_, _, topic, handler)| (topic, handler))
            .collect()
    }

    pub(crate) fn symbol_module<'a>(&'a self, import: &'a FromImportDecl) -> &'a str {
        if !self.symbol_origins.is_empty()
            && let Some(origin) = self.symbol_origins.get(&import.path.display_str())
        {
            return origin;
        }
        import.path.last_segment()
    }
}
