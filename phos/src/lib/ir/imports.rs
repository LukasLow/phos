use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModulePath {
    /// Quoted manifest name or dependency alias, separate from the module suffix.
    pub root: Option<String>,
    /// 0 = absolute, 1 = `.foo` (current dir), 2 = `..foo` (parent dir), etc.
    pub relative_dots: usize,
    /// Colon-separated path segments (e.g. `["httpapi", "routes"]` or `["types", "user"]`).
    pub segments: Vec<String>,
    pub span: Span,
}

impl ModulePath {
    pub fn is_bare(&self) -> bool {
        self.root.is_none() && self.relative_dots == 0
    }

    pub fn last_segment(&self) -> &str {
        self.segments
            .last()
            .map(String::as_str)
            .or(self.root.as_deref())
            .unwrap_or("")
    }

    pub fn display_str(&self) -> String {
        let mut s = ".".repeat(self.relative_dots);
        if let Some(root) = &self.root {
            s.push_str(&format!("{root:?}"));
            if !self.segments.is_empty() {
                s.push(':');
            }
        }
        s.push_str(&self.segments.join(":"));
        s
    }
}

#[derive(Debug, Clone)]
pub struct ImportDecl {
    pub exported: bool,
    pub path: ModulePath,
    pub alias: Option<String>,
    pub span: Span,
}

impl ImportDecl {
    pub fn local_name(&self) -> &str {
        self.alias
            .as_deref()
            .unwrap_or_else(|| self.path.last_segment())
    }
}

#[derive(Debug, Clone)]
pub struct ImportedSymbol {
    pub name: String,
    pub alias: Option<String>,
    pub span: Span,
}

impl ImportedSymbol {
    pub fn local_name(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone)]
pub struct FromImportDecl {
    pub exported: bool,
    pub path: ModulePath,
    pub symbols: Vec<ImportedSymbol>,
    pub span: Span,
}
