use crate::ast::*;
use crate::lexer::{Token, TokenKind};
use crate::span::{PhosError, Span};

struct IfParts {
    branches: Vec<(Expr, Vec<Stmt>)>,
    else_body: Option<Vec<Stmt>>,
    span: Span,
}

pub struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    file: &'a str,
    current_foreign: Option<ForeignLang>,
    wide_locals: Option<usize>,
    wide_return: Option<WideIntKind>,
    wide_call_signatures: std::collections::HashMap<String, WideSignature>,
    wide_body_errors: Vec<PhosError>,
    in_test: bool,
    dotted_paths: Vec<ModuleDot>,
}

pub fn parse(tokens: Vec<Token>, file: &str) -> Result<Program, PhosError> {
    let (program, dots) = parse_for_lint(tokens, file)?;
    if let Some(dot) = dots.first() {
        return Err(dot.error(file));
    }
    Ok(program)
}

/// Preserve invalid type and pattern separators for a source-only lint preview.
/// Expressions already distinguish ModuleAccess from Field in the AST.
pub(crate) fn parse_for_lint(
    tokens: Vec<Token>,
    file: &str,
) -> Result<(Program, Vec<ModuleDot>), PhosError> {
    let _timing = crate::timings::span("parsing");
    // Move the existing token vector through the isolated header scan once.
    // No original parser state or speculative source ranges survive it.
    let mut header_parser = Parser::new(tokens, file);
    let signatures = if header_parser.tokens.iter().any(|token| {
        matches!(&token.kind, TokenKind::Ident(name) if WideIntKind::from_name(name).is_some())
    }) {
        header_parser.wide_header_prepass().unwrap_or_default()
    } else {
        Default::default()
    };
    let mut p = Parser::new(header_parser.tokens, file);
    p.wide_call_signatures = signatures;
    let program = p.parse_program()?;
    p.validate_wide_program(&program, true)?;
    if !p.wide_call_signatures.is_empty()
        && p.wide_call_signatures != wide_signatures(&program, file)?
    {
        return Err(PhosError::new(
            file,
            Span::point(1, 1),
            "I256/U256: Funktionssignaturen stimmen nicht mit dem Header überein.",
        ));
    }
    if !has_wide_signature(&program) && !p.wide_body_errors.is_empty() {
        return Err(p.wide_body_errors.remove(0));
    }
    Ok((program, p.dotted_paths))
}

impl<'a> Parser<'a> {
    fn new(tokens: Vec<Token>, file: &'a str) -> Self {
        Self {
            tokens,
            pos: 0,
            file,
            current_foreign: None,
            wide_locals: None,
            wide_return: None,
            wide_call_signatures: Default::default(),
            wide_body_errors: Vec::new(),
            in_test: false,
            dotted_paths: Vec::new(),
        }
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }

    fn peek_n(&self, offset: usize) -> &Token {
        &self.tokens[(self.pos + offset).min(self.tokens.len() - 1)]
    }

    fn bump(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn check(&self, kind: &TokenKind) -> bool {
        &self.peek().kind == kind
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, what: &str) -> Result<Token, PhosError> {
        if self.check(kind) {
            Ok(self.bump())
        } else {
            Err(PhosError::new(
                self.file,
                self.peek().span,
                format!("Erwartet: {what}, gefunden: {:?}.", self.peek().kind),
            ))
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), PhosError> {
        if matches!(self.peek().kind, TokenKind::Start | TokenKind::Wait) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "`start` und `wait` sind reservierte Schlüsselwörter und keine Namen.",
            ));
        }
        match &self.peek().kind {
            TokenKind::Ident(name) => {
                let name = name.clone();
                let span = self.bump().span;
                Ok((name, span))
            }
            _ => Err(PhosError::new(
                self.file,
                self.peek().span,
                format!("Erwartet: {what}, gefunden: {:?}.", self.peek().kind),
            )),
        }
    }

    fn skip_newlines(&mut self) {
        while self.eat(&TokenKind::Newline) {}
    }

    fn parse_generics(&mut self) -> Result<Vec<String>, PhosError> {
        if self.check(&TokenKind::Lt) {
            return Err(PhosError::new(
                self.file,
                self.peek().span,
                "In Phos werden generische Parameter mit `[...]` statt `<...>` geschrieben.",
            )
            .with_hint("Beispiel: `def first[Item](items List[Item]) -> Item?:`"));
        }
        let mut params = Vec::new();
        if self.eat(&TokenKind::LBracket) {
            while !self.check(&TokenKind::RBracket) && !self.check(&TokenKind::Eof) {
                let (name, _) = self.expect_ident("Typparameter")?;
                let bound = if matches!(&self.peek().kind, TokenKind::Ident(_)) {
                    let mut bounds = vec![self.expect_ident("Contract")?.0];
                    while self.eat(&TokenKind::BitAnd) {
                        bounds.push(self.expect_ident("Contract")?.0);
                    }
                    format!(": {}", bounds.join(" & "))
                } else {
                    String::new()
                };
                params.push(format!("{name}{bound}"));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBracket, "`]`")?;
        }
        Ok(params)
    }

    fn parse_program(&mut self) -> Result<Program, PhosError> {
        let mut imports = Vec::new();
        let mut module_docs = None;
        let mut apis = Vec::new();
        let mut contracts = std::collections::BTreeMap::new();
        let mut tests = Vec::new();
        let mut from_imports = Vec::new();
        let mut items = Vec::new();
        let mut comptime_ifs = Vec::new();

        self.skip_newlines();
        while !self.check(&TokenKind::Eof) {
            if self.word("contract") && matches!(self.peek_n(1).kind, TokenKind::Ident(_)) {
                self.bump();
                let (name, span) = self.expect_ident("Contract-Name")?;
                if matches!(name.as_str(), "Ord" | "Clone")
                    || !name.starts_with(char::is_uppercase)
                    || contracts.contains_key(&name)
                {
                    return Err(PhosError::new(
                        self.file,
                        span,
                        format!("Ungültiger oder bereits belegter Contract `{name}`."),
                    ));
                }
                self.expect(&TokenKind::Colon, "`:`")?;
                self.skip_newlines();
                self.expect(&TokenKind::Indent, "eingerückte Methodensignaturen")?;
                let mut methods: Vec<FnDecl> = Vec::new();
                self.skip_newlines();
                while !self.eat(&TokenKind::Dedent) {
                    let method = self.parse_fn(true)?;
                    if !method.has_self()
                        || method.params.iter().skip(1).any(|p| p.is_self)
                        || method.receiver.is_some()
                        || method.foreign.is_some()
                        || !method.generics.is_empty()
                        || methods.iter().any(|m| m.name == method.name)
                        || !matches!(
                            method.params[0].attach,
                            None | Some(AttachKind::Read | AttachKind::Mut)
                        )
                    {
                        return Err(PhosError::new(
                            self.file,
                            method.span,
                            "Erwartet eindeutige Contract-Methode mit self oder self!mut",
                        ));
                    }
                    methods.push(method);
                    self.skip_newlines();
                }
                contracts.insert(name, methods);
                self.skip_newlines();
                continue;
            }
            if self.word("api")
                && matches!(&self.peek_n(1).kind, TokenKind::Ident(s) if s == "module")
            {
                if module_docs.is_some() {
                    return Err(PhosError::new(
                        self.file,
                        self.peek().span,
                        "Doppelter api module-Block.",
                    ));
                }
                module_docs = Some(self.parse_module_docs()?);
                self.skip_newlines();
                continue;
            }
            if self.word("api")
                && (self.peek_n(1).kind == TokenKind::Fn
                    || matches!(&self.peek_n(1).kind,TokenKind::Ident(s) if s=="templ"))
            {
                let (contract, cases) = self.parse_api()?;
                if contract.removed.is_none() {
                    tests.extend(cases);
                }
                apis.push(contract);
                self.skip_newlines();
                continue;
            }
            if self.word("test") && matches!(self.peek_n(1).kind, TokenKind::Str(_)) {
                tests.push(self.parse_test()?);
                self.skip_newlines();
                continue;
            }
            self.parse_top_decl(
                &mut imports,
                &mut from_imports,
                &mut items,
                &mut comptime_ifs,
            )?;
            self.skip_newlines();
        }

        crate::api::validate_entries(&apis, self.file)?;
        Ok(Program {
            contracts,
            requirements: Default::default(),
            module_docs,
            apis,
            tests,
            origins: Default::default(),
            constants: items
                .iter()
                .filter_map(|i| {
                    if let Item::Const(c) = i {
                        Some((c.name.clone(), c.value.clone()))
                    } else {
                        None
                    }
                })
                .collect(),
            build_modules: Default::default(),
            symbol_origins: Default::default(),
            imports,
            from_imports,
            items,
            comptime_ifs,
        })
    }

    fn parse_top_decl(
        &mut self,
        imports: &mut Vec<ImportDecl>,
        from_imports: &mut Vec<FromImportDecl>,
        items: &mut Vec<Item>,
        comptime_ifs: &mut Vec<TopComptimeIf>,
    ) -> Result<(), PhosError> {
        match &self.peek().kind {
            TokenKind::Import | TokenKind::Include => imports.extend(self.parse_import()?),
            TokenKind::From => from_imports.push(self.parse_from_import()?),
            TokenKind::Type if matches!(&self.peek_n(2).kind,TokenKind::Ident(s) if s=="unit") => {
                items.push(Item::Unit(self.parse_unit()?))
            }
            TokenKind::Type => items.push(self.parse_type_decl()?),
            TokenKind::Ident(_) => items.push(Item::Const(self.parse_top_const()?)),
            TokenKind::Struct | TokenKind::Enum => {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Veraltetes struct oder enum. Verwende type Name all: oder type Name one:",
                ));
            }
            TokenKind::Fn => items.push(Item::Fn(self.parse_fn(false)?)),
            TokenKind::Comptime => comptime_ifs.push(self.parse_top_comptime_if()?),
            TokenKind::Extern => {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "In Phos gibt es kein freies `extern` auf Dateiebene.",
                )
                .with_hint("`extern \"...\"` darf ausschließlich innerhalb einer `def!c`- oder `def!rs`-Funktion stehen."));
            }
            _ => {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    format!(
                        "Unerwartetes Token auf oberster Ebene: {:?} (erwartet: `import`, `from`, `comptime if`, `def`/`fn`, `struct` oder `enum`).",
                        self.peek().kind
                    ),
                ));
            }
        }
        Ok(())
    }

    fn parse_top_block(&mut self) -> Result<TopBlock, PhosError> {
        self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")?;
        self.expect(&TokenKind::Indent, "eingerückter `comptime if`-Block")?;
        let mut block = TopBlock::default();
        self.skip_newlines();
        while !self.check(&TokenKind::Dedent) && !self.check(&TokenKind::Eof) {
            self.parse_top_decl(
                &mut block.imports,
                &mut block.from_imports,
                &mut block.items,
                &mut block.comptime_ifs,
            )?;
            self.skip_newlines();
        }
        self.expect(&TokenKind::Dedent, "Ende des `comptime if`-Blocks")?;
        Ok(block)
    }

    fn parse_top_comptime_if(&mut self) -> Result<TopComptimeIf, PhosError> {
        let start = self.expect(&TokenKind::Comptime, "`comptime`")?.span;
        self.expect(&TokenKind::If, "`if` nach `comptime`")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "`:` nach `comptime if`-Bedingung")?;
        let body = self.parse_top_block()?;
        let mut branches = vec![(cond, body)];
        self.skip_newlines();
        while self.eat(&TokenKind::ElseIf) {
            let econd = self.parse_expr()?;
            self.expect(&TokenKind::Colon, "`:` nach `elseif`-Bedingung")?;
            let ebody = self.parse_top_block()?;
            branches.push((econd, ebody));
            self.skip_newlines();
        }
        let else_body = if self.eat(&TokenKind::Else) {
            if self.check(&TokenKind::If) {
                return Err(PhosError::new(
                    self.file,
                    self.peek().span,
                    "Phos nutzt `elseif` statt `else if`.",
                )
                .with_hint("Schreibe `elseif <Bedingung>:` statt `else if <Bedingung>:`."));
            }
            self.expect(&TokenKind::Colon, "else:")?;
            Some(self.parse_top_block()?)
        } else {
            None
        };

        Ok(TopComptimeIf {
            branches,
            else_body,
            span: start,
        })
    }
}

impl Pattern {
    pub fn span(&self) -> Span {
        match self {
            Pattern::Condition(e) => e.span(),
            Pattern::Wildcard(s)
            | Pattern::Ident(_, s)
            | Pattern::Int(_, s)
            | Pattern::Str(_, s)
            | Pattern::Variant { span: s, .. } => *s,
        }
    }
}

pub(crate) fn constant_expr(source: &str) -> Result<Expr, String> {
    let tokens = crate::lexer::lex(source, "templ").map_err(|e| e.message)?;
    let mut parser = Parser::new(tokens, "templ");
    let expr = parser.parse_expr().map_err(|e| e.message)?;
    parser.skip_newlines();
    parser
        .expect(&TokenKind::Eof, "Ende des Ausdrucks")
        .map_err(|e| e.message)?;
    Ok(expr)
}

mod api;
mod assignments;
mod branches;
mod constants;
mod declarations;
mod docs;
mod expressions;
mod foreign;
mod functions;
mod imports;
mod loops;
mod objects;
mod operators;
mod patterns;
mod primary;
mod statements;
mod types;
mod units;
mod wide_locals;
pub(crate) use wide_locals::{
    WideSignature, has_wide_signature, validate_signature_module, wide_signatures,
};
