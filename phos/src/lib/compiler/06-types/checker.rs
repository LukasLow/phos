use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::codegen::{ParamPass, param_pass_mode};
use crate::span::{PhosError, Span};

/// Classification of an identifier according to Phos Chapter 01 naming rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// Typ oder Variante: beginnt mit A-Z, >= 2 Zeichen, mindestens ein a-z (`User`, `HttpServer`, `IoErr`).
    Type,
    /// Feste Bindung (`GROSS`): nur A-Z, 0-9, `_`, >= 2 Zeichen nach optionalem `_` (`LIMIT`, `MAX_USERS`).
    Const,
    /// Normaler Name (`klein`): beginnt mit a-z (nach optionalem `_`), nur a-z, 0-9, `_`, >= 2 Zeichen (`count`, `_res`).
    Lower,
    /// Wildcard `_`.
    Wildcard,
    /// Ein-Buchstaben-Name (`x`, `i`, `a`, `T`, `X`, `_x`).
    TooShort,
    /// Ungültige Mischung (z. B. `myVar`, `__`, `_1`).
    Invalid,
}

pub fn classify_name(name: &str) -> NameKind {
    if name.starts_with("__hl_") {
        return NameKind::Lower;
    }
    if name == "_" {
        return NameKind::Wildcard;
    }
    let core = name.strip_prefix('_').unwrap_or(name);
    let mut chars = core.chars();
    let Some(first) = chars.next() else {
        return NameKind::Invalid;
    };
    if core.len() < 2 {
        if first.is_ascii_alphabetic() {
            return NameKind::TooShort;
        }
        return NameKind::Invalid;
    }
    if first.is_ascii_uppercase() {
        let has_lower = core.chars().any(|c| c.is_ascii_lowercase());
        if has_lower {
            if core.chars().all(|c| c.is_ascii_alphanumeric()) {
                NameKind::Type
            } else {
                NameKind::Invalid
            }
        } else if core
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            NameKind::Const
        } else {
            NameKind::Invalid
        }
    } else if first.is_ascii_lowercase() {
        if core
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            NameKind::Lower
        } else {
            NameKind::Invalid
        }
    } else {
        NameKind::Invalid
    }
}

pub fn is_const_name(name: &str) -> bool {
    classify_name(name) == NameKind::Const
}

pub fn is_type_name(name: &str) -> bool {
    classify_name(name) == NameKind::Type
}

pub fn is_lower_name(name: &str) -> bool {
    classify_name(name) == NameKind::Lower
}

/// Non-fatal compiler warning (e.g. unused local variable).
#[derive(Debug, Clone)]
pub struct PhosWarning {
    pub file: String,
    pub span: Span,
    pub message: String,
    pub hint: Option<String>,
}

impl PhosWarning {
    pub fn render(&self, source: &str) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Warnung [{}:{}:{}]: {}\n",
            self.file, self.span.line, self.span.col_start, self.message
        ));
        if let Some(line_text) = source.lines().nth(self.span.line.saturating_sub(1)) {
            let gutter = format!("{}", self.span.line);
            out.push_str(&format!("  {} | {}\n", gutter, line_text));
            let pad = " ".repeat(gutter.len() + 3 + self.span.col_start.saturating_sub(1));
            let len = self.span.col_end.saturating_sub(self.span.col_start).max(1);
            out.push_str(&format!("{}{}\n", pad, "^".repeat(len)));
        }
        if let Some(hint) = &self.hint {
            out.push_str(&format!("  Hinweis: {}\n", hint));
        }
        out
    }
}

#[derive(Debug, Clone, Default)]
pub struct CheckOutput {
    pub warnings: Vec<PhosWarning>,
}

#[derive(Debug, Clone)]
struct VarInfo {
    span: Span,
    definition_span: Option<Span>,
    is_const: bool,
    is_read_borrowed: bool,
    is_mut_borrow: bool,
    is_param: bool,
    used: bool,
    suppress_unused: bool,
}

/// Distinguishes lexical declarations from forward-visible function names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefinitionKind {
    Local,
    Function,
}

/// A positive ordinary occurrence, resolved in the same checker scope as
/// compilation. The ranges belong to the same original parsed program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectCallSpans {
    pub call_span: Span,
    pub argument_spans: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDefinition {
    pub name: String,
    pub occurrence_span: Span,
    pub declaration_span: Span,
    pub kind: DefinitionKind,
    pub call: Option<DirectCallSpans>,
}

/// Direct imported call evidence only; the observed workspace graph must
/// separately prove the exact provider and target declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedCallSite {
    pub module: Option<String>,
    pub name: String,
    pub span: Span,
    pub arity: usize,
    pub call_span: Span,
    pub argument_spans: Vec<Span>,
}

/// Opt-in actual lexical evidence for completion at a whole ordinary bare call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BareCallPrefix {
    pub name: String,
    pub span: Span,
    pub arity: usize,
    pub shadows: Vec<String>,
}

/// Opt-in actual in-scope declarations for a whole ordinary value prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalValuePrefix {
    pub name: String,
    pub span: Span,
    pub candidates: Vec<(String, Span)>,
}

#[derive(Default)]
struct DefinitionImports {
    modules: HashSet<String>,
    symbols: HashSet<String>,
}

impl DefinitionImports {
    fn contains(&self, name: &str) -> bool {
        self.modules.contains(name) || self.symbols.contains(name)
    }

    fn from_program(program: &Program) -> Option<Self> {
        let mut result = Self::default();
        let relative = |p: &ModulePath| {
            p.root.is_none()
                && p.relative_dots == 1
                && matches!(p.segments.as_slice(), [name] if direct_definition_function_name(name))
        };
        for import in &program.imports {
            let name = import.local_name();
            if !relative(&import.path)
                || !direct_definition_function_name(name)
                || result.contains(name)
            {
                return None;
            }
            result.modules.insert(name.to_owned());
        }
        for import in &program.from_imports {
            if !relative(&import.path) {
                return None;
            }
            for symbol in &import.symbols {
                let name = symbol.local_name();
                if !direct_definition_function_name(name)
                    || !direct_definition_function_name(&symbol.name)
                    || result.contains(name)
                {
                    return None;
                }
                result.symbols.insert(name.to_owned());
            }
        }
        (!result.modules.is_empty() || !result.symbols.is_empty()).then_some(result)
    }
}

const MAX_LOCAL_DEFINITIONS: usize = 128;

fn ordinary_definition_type(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { path, args, .. }
        if args.is_empty() && matches!(path.as_slice(), [name]
            if matches!(name.as_str(), "Int" | "Str" | "Bool" | "F32" | "F64"
                | "I8" | "I16" | "I32" | "I64" | "I128"
                | "U8" | "U16" | "U32" | "U64" | "U128")))
}

type DefinitionFunctions = HashMap<String, (Span, usize)>;

fn direct_definition_function_name(name: &str) -> bool {
    is_lower_name(name) && !name.starts_with('_') && !matches!(name, "main" | "print" | "len")
}

fn ordinary_definition_expr(
    expr: &Expr,
    functions: &DefinitionFunctions,
    imports: Option<&DefinitionImports>,
    allow_call: bool,
) -> bool {
    match expr {
        Expr::Int(..) | Expr::Float(..) | Expr::Str(..) | Expr::Bool(..) | Expr::Ident(..) => true,
        Expr::Unary { expr, .. } => ordinary_definition_expr(expr, functions, imports, allow_call),
        Expr::Binary { left, right, .. } => {
            ordinary_definition_expr(left, functions, imports, allow_call)
                && ordinary_definition_expr(right, functions, imports, allow_call)
        }
        Expr::Call { callee, args, .. } if allow_call => {
            let known = match callee.as_ref() {
                Expr::Ident(name, _) => {
                    direct_definition_function_name(name)
                        && (functions
                            .get(name)
                            .is_some_and(|(_, arity)| *arity == args.len())
                            || imports.is_some_and(|i| i.symbols.contains(name)))
                }
                Expr::ModuleAccess { module, member, .. } => imports.is_some_and(|i| {
                    i.modules.contains(module) && direct_definition_function_name(member)
                }),
                _ => false,
            };
            known
                && args.iter().all(|arg| {
                    arg.name.is_none()
                        && ordinary_definition_expr(&arg.value, functions, imports, false)
                })
        }
        _ => false,
    }
}

fn ordinary_definition_stmts(
    body: &[Stmt],
    functions: &DefinitionFunctions,
    imports: Option<&DefinitionImports>,
    depth: usize,
) -> bool {
    if depth > 32 {
        return false;
    }
    body.iter().all(|stmt| match stmt {
        Stmt::Bind {
            name, ty, value, ..
        } => {
            is_lower_name(name)
                && !name.starts_with("__")
                && !functions.contains_key(name.as_str())
                && !imports.is_some_and(|i| i.contains(name))
                && ty.as_ref().is_none_or(ordinary_definition_type)
                && ordinary_definition_expr(value, functions, imports, true)
        }
        Stmt::Assign {
            target: Expr::Ident(name, _),
            ty: None,
            value,
            ..
        } => {
            is_lower_name(name)
                && !name.starts_with("__")
                && !functions.contains_key(name.as_str())
                && !imports.is_some_and(|i| i.contains(name))
                && ordinary_definition_expr(value, functions, imports, true)
        }
        Stmt::Return { value, .. } => value
            .as_ref()
            .is_none_or(|value| ordinary_definition_expr(value, functions, imports, true)),
        // A whole ordinary direct call in statement position has the same
        // checked lexical/arity evidence as a direct binding or return.
        // Do not admit compound expressions, nested calls or named/complex
        // operands into this additional context.
        Stmt::Expr { expr, .. } => {
            matches!(expr,Expr::Call{args,..}
            if args.iter().all(|arg|arg.name.is_none() && completion_atom(&arg.value)))
                && ordinary_definition_expr(expr, functions, imports, true)
        }
        // The checker already evaluates each ordinary condition in the
        // enclosing lexical scope and pushes/pops each branch separately.
        // No compile-time or expression-valued branches are admitted.
        Stmt::If {
            branches,
            else_body,
            ..
        } => {
            !branches.is_empty()
                && branches.iter().all(|(condition, statements)| {
                    ordinary_definition_expr(condition, functions, imports, true)
                        && ordinary_definition_stmts(statements, functions, imports, depth + 1)
                })
                && else_body.as_ref().is_none_or(|statements| {
                    ordinary_definition_stmts(statements, functions, imports, depth + 1)
                })
        }
        _ => false,
    })
}

fn ordinary_definition_functions(
    program: &Program,
    imports: Option<&DefinitionImports>,
) -> Option<DefinitionFunctions> {
    if !program.contracts.is_empty()
        || !program.requirements.is_empty()
        || program.module_docs.is_some()
        || !program.apis.is_empty()
        || !program.tests.is_empty()
        || !program.origins.is_empty()
        || !program.constants.is_empty()
        || !program.comptime_ifs.is_empty()
        || !program.build_modules.is_empty()
        || (imports.is_none() && (!program.imports.is_empty() || !program.from_imports.is_empty()))
        || !program.symbol_origins.is_empty()
    {
        return None;
    }
    let mut functions = DefinitionFunctions::new();
    for item in &program.items {
        let Item::Fn(f) = item else { return None };
        if f.name_span.line == 0
            || f.name_span.col_start == 0
            || f.name_span.col_end.checked_sub(f.name_span.col_start) != Some(f.name.len())
            || imports.is_some_and(|i| i.contains(&f.name))
            || functions
                .insert(f.name.clone(), (f.name_span, f.params.len()))
                .is_some()
        {
            return None;
        }
    }
    program
        .items
        .iter()
        .all(|item| {
            let Item::Fn(f) = item else { return false };
            f.receiver.is_none()
                && f.foreign.is_none()
                && f.generics.is_empty()
                && !f.name.starts_with("__")
                && f.params.iter().all(|p| {
                    !p.is_self
                        && p.attach.is_none()
                        && !functions.contains_key(p.name.as_str())
                        && !imports.is_some_and(|i| i.contains(&p.name))
                        && p.ty.as_ref().is_some_and(ordinary_definition_type)
                })
                && f.ret
                    .as_ref()
                    .is_none_or(|ret| ret.attach.is_none() && ordinary_definition_type(&ret.ty))
                && ordinary_definition_stmts(&f.body, &functions, imports, 0)
        })
        .then_some(functions)
}

// Completion deliberately has its own gate. An unresolved callee prefix
// is not definition evidence, and candidate names may genuinely be shadowed.
fn ordinary_completion_headers(program: &Program) -> bool {
    if !program.contracts.is_empty()
        || !program.requirements.is_empty()
        || program.module_docs.is_some()
        || !program.apis.is_empty()
        || !program.tests.is_empty()
        || !program.origins.is_empty()
        || !program.constants.is_empty()
        || !program.comptime_ifs.is_empty()
        || !program.build_modules.is_empty()
        || !program.imports.is_empty()
        || !program.from_imports.is_empty()
        || !program.symbol_origins.is_empty()
    {
        return false;
    }
    let mut names = HashSet::new();
    program.items.iter().all(|item| {
        let Item::Fn(f) = item else {
            return false;
        };
        f.receiver.is_none()
            && f.foreign.is_none()
            && f.generics.is_empty()
            && is_lower_name(&f.name)
            && !f.name.starts_with("__")
            && f.name_span.line != 0
            && f.name_span.col_start != 0
            && f.name_span.col_end.checked_sub(f.name_span.col_start) == Some(f.name.len())
            && names.insert(f.name.as_str())
            && f.params.iter().all(|p| {
                !p.is_self
                    && p.attach.is_none()
                    && p.ty.as_ref().is_some_and(ordinary_definition_type)
            })
            && f.ret
                .as_ref()
                .is_none_or(|ret| ret.attach.is_none() && ordinary_definition_type(&ret.ty))
    })
}

fn completion_atom(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Int(..) | Expr::Float(..) | Expr::Str(..) | Expr::Bool(..) | Expr::Ident(..)
    )
}

fn completion_scalar(expr: &Expr, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    match expr {
        Expr::Unary { expr, .. } => completion_scalar(expr, depth + 1),
        Expr::Binary { left, right, .. } => {
            completion_scalar(left, depth + 1) && completion_scalar(right, depth + 1)
        }
        atom => completion_atom(atom),
    }
}

fn bare_call_shape(expr: &Expr) -> bool {
    matches!(expr,Expr::Call{callee,args,..} if matches!(callee.as_ref(),Expr::Ident(..)) && args.len()<=128 && args.iter().all(|arg|arg.name.is_none() && completion_atom(&arg.value)))
}

fn bare_completion_body(body: &[Stmt], depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    let value = |value: &Expr| completion_scalar(value, 0) || bare_call_shape(value);
    body.iter().all(|stmt| match stmt {
        Stmt::Bind {
            name,
            ty,
            value: expr,
            ..
        } => {
            matches!(
                classify_name(name),
                NameKind::Lower | NameKind::Const | NameKind::Wildcard
            ) && !name.starts_with("__")
                && ty.as_ref().is_none_or(ordinary_definition_type)
                && value(expr)
        }
        Stmt::Return { value: expr, .. } => expr.as_ref().is_none_or(value),
        Stmt::Expr { expr, .. } => bare_call_shape(expr),
        Stmt::If {
            branches,
            else_body,
            ..
        } => {
            !branches.is_empty()
                && branches.iter().all(|(cond, stmts)| {
                    completion_scalar(cond, 0) && bare_completion_body(stmts, depth + 1)
                })
                && else_body
                    .as_ref()
                    .is_none_or(|stmts| bare_completion_body(stmts, depth + 1))
        }
        _ => false,
    })
}

/// Separate completion-only pass. The normal checker decides known local
/// binding errors, and a prefix never becomes positive definition evidence.
pub fn bare_call_completions(program: &Program, file: &str) -> Option<Vec<BareCallPrefix>> {
    if !ordinary_completion_headers(program)
        || !program
            .items
            .iter()
            .all(|item| matches!(item,Item::Fn(f) if bare_completion_body(&f.body,0)))
    {
        return None;
    }
    let mut checker = Checker::new(file);
    checker.bare_call_prefixes = Some(Vec::new());
    checker.run(program, std::iter::empty()).ok()?;
    checker.bare_call_prefixes
}

fn local_value_scalar(expr: &Expr, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    match expr {
        Expr::Unary { op, expr, .. } => {
            matches!(op, UnaryOp::Neg | UnaryOp::Not) && local_value_scalar(expr, depth + 1)
        }
        Expr::Binary {
            op, left, right, ..
        } => {
            matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::FloorDiv
                    | BinaryOp::Rem
                    | BinaryOp::Eq
                    | BinaryOp::Ne
                    | BinaryOp::Lt
                    | BinaryOp::Le
                    | BinaryOp::Gt
                    | BinaryOp::Ge
                    | BinaryOp::And
                    | BinaryOp::Or
            ) && local_value_scalar(left, depth + 1)
                && local_value_scalar(right, depth + 1)
        }
        atom => completion_atom(atom),
    }
}

fn ordinary_local_value_body(body: &[Stmt]) -> bool {
    body.iter().all(|stmt| match stmt {
        Stmt::Bind {
            name, ty, value, ..
        } => {
            is_lower_name(name)
                && !name.starts_with("__")
                && ty.as_ref().is_none_or(ordinary_definition_type)
                && local_value_scalar(value, 0)
        }
        Stmt::Assign {
            target: Expr::Ident(name, _),
            ty: None,
            value,
            ..
        } => direct_definition_function_name(name) && local_value_scalar(value, 0),
        Stmt::Return { value, .. } => value
            .as_ref()
            .is_none_or(|value| local_value_scalar(value, 0)),
        _ => false,
    })
}

fn exact_plain_parameter(p: &Param) -> bool {
    let (Some(name), Some(TypeExpr::Named { span, .. })) = (p.name_span, p.ty.as_ref()) else {
        return false;
    };
    !p.is_self
        && p.attach.is_none()
        && direct_definition_function_name(&p.name)
        && name.line > 0
        && name.col_start > 0
        && name.line == span.line
        && name.col_end.checked_sub(name.col_start) == Some(p.name.len())
        && name.col_start == p.span.col_start
        && name.col_end < span.col_start
        && span.col_end <= p.span.col_end
}

/// Separate straight-line value-prefix pass. Candidate declarations come
/// from the actual checker scopes; an unbound prefix itself is not a read
/// or a claim that the resulting program would compile.
pub fn local_value_prefixes(program: &Program, file: &str) -> Option<Vec<LocalValuePrefix>> {
    ordinary_definition_functions(program, None)?;
    if !ordinary_completion_headers(program) || !program.items.iter().all(|item|matches!(item,Item::Fn(f) if f.params.iter().all(exact_plain_parameter) && ordinary_local_value_body(&f.body))) {return None;}
    let mut checker = Checker::new(file);
    checker.local_value_prefixes = Some(Vec::new());
    checker.run(program, std::iter::empty()).ok()?;
    checker.local_value_prefixes
}

/// Opt-in, bounded evidence for ordinary local/parameter reads, plain
/// local assignment targets, and direct named ordinary free-function calls.
/// Unsupported syntax, a binding-check error or overflow yields no evidence.
/// This is not a full type check, reference index or general name resolver.
pub fn local_definitions(program: &Program, file: &str) -> Option<Vec<LocalDefinition>> {
    let functions = ordinary_definition_functions(program, None)?;
    let mut checker = Checker::new(file);
    checker.local_definitions = Some(Vec::new());
    checker.definition_functions = Some(functions);
    checker.run(program, std::iter::empty()).ok()?;
    (!checker.local_definition_overflow).then_some(checker.local_definitions?)
}

/// Bounded direct call evidence for a program with only simple relative
/// imports and ordinary scalar signatures. This does not resolve providers.
pub fn imported_call_sites(program: &Program, file: &str) -> Option<Vec<ImportedCallSite>> {
    let imports = DefinitionImports::from_program(program)?;
    let functions = ordinary_definition_functions(program, Some(&imports))?;
    let mut checker = Checker::new(file);
    checker.definition_functions = Some(functions);
    checker.definition_imports = Some(imports);
    checker.imported_calls = Some(Vec::new());
    checker.run(program, std::iter::empty()).ok()?;
    (!checker.imported_call_overflow).then_some(checker.imported_calls?)
}

/// Only an ordinary scalar, receiverless, unattached exact-arity target
/// can satisfy an imported direct-call fact. This is signature evidence,
/// not a full argument type check or a general reference index.
pub fn ordinary_imported_call_target(f: &FnDecl, arity: usize) -> bool {
    direct_definition_function_name(&f.name)
        && f.receiver.is_none()
        && f.foreign.is_none()
        && f.generics.is_empty()
        && f.params.len() == arity
        && f.params.iter().all(|p| {
            !p.is_self && p.attach.is_none() && p.ty.as_ref().is_some_and(ordinary_definition_type)
        })
        && f.ret
            .as_ref()
            .is_none_or(|ret| ret.attach.is_none() && ordinary_definition_type(&ret.ty))
}

/// Exact provenance of the first ordinary strict module-access error.
#[derive(Debug, Clone)]
pub struct EditorModuleDot {
    pub span: Span,
    pub module: String,
    pub member: String,
    pub error: PhosError,
}

/// Opt-in source-only probe; the ordinary checker remains strict and the
/// lint-only fix collection is never enabled here.
pub fn check_program_for_editor_module_dot(
    program: &Program,
    file: &str,
) -> Option<EditorModuleDot> {
    let mut checker = Checker::new(file);
    checker.capture_module_dot = true;
    let error = checker.run(program, std::iter::empty()).err()?;
    let dot = checker.editor_module_dot?;
    (error.span == dot.error.span
        && error.file == dot.error.file
        && error.message == dot.error.message
        && error.hint == dot.error.hint)
        .then_some(dot)
}

pub fn check_program(program: &Program, file: &str) -> Result<CheckOutput, PhosError> {
    check_with_imports(program, file, std::iter::empty(), std::iter::empty())
}

/// Resolve direct type aliases from the exporting module, including re-exports.
/// The two iterators follow module and from-imports in source order.
pub(crate) fn check_with_imports<'a>(
    program: &Program,
    file: &str,
    modules: impl Iterator<Item = Option<&'a crate::codegen::ModuleApi>>,
    imports: impl Iterator<Item = Option<&'a crate::codegen::ModuleApi>>,
) -> Result<CheckOutput, PhosError> {
    let _timing = crate::timings::span("type-analysis");
    let mut checker = Checker::new(file);
    for (imp, api) in program.imports.iter().zip(modules) {
        if imp.path.is_bare()
            && let Some(api) = api
        {
            checker
                .type_names
                .extend(api.units.declared_names().cloned());
        }
    }
    checker.run(program, imports)?;
    checker
        .warnings
        .sort_by_key(|w| (w.span.line, w.span.col_start));
    Ok(CheckOutput {
        warnings: checker.warnings,
    })
}

/// Use the same lexical scopes as compilation. Never guess which side
/// of a name collision a dot belongs to if binding analysis fails.
pub(crate) fn module_dots(
    program: &Program,
    file: &str,
    type_dots: Vec<ModuleDot>,
) -> Vec<ModuleDot> {
    let mut checker = Checker::new(file);
    checker.fixes = Some(type_dots);
    // Source-only lint cannot enumerate implicit unit types provided by
    // subpackages. Preserve potential scale accesses, even when a regular
    // module alias must first be renamed to resolve a conflict.
    if program.imports.iter().any(|i| i.path.is_bare()) {
        checker.type_names.extend(
            program
                .imports
                .iter()
                .filter(|i| {
                    crate::comptime::is_builtin_build_import(i)
                        || i.local_name().starts_with(char::is_uppercase)
                })
                .map(|i| i.local_name().to_owned()),
        );
    }
    if checker.run(program, std::iter::empty()).is_err() {
        return Vec::new();
    }
    checker.fixes.unwrap_or_default()
}

struct Checker<'a> {
    fixes: Option<Vec<ModuleDot>>,
    capture_module_dot: bool,
    editor_module_dot: Option<EditorModuleDot>,
    local_definitions: Option<Vec<LocalDefinition>>,
    local_definition_overflow: bool,
    definition_functions: Option<DefinitionFunctions>,
    definition_imports: Option<DefinitionImports>,
    imported_calls: Option<Vec<ImportedCallSite>>,
    imported_call_overflow: bool,
    bare_call_prefixes: Option<Vec<BareCallPrefix>>,
    local_value_prefixes: Option<Vec<LocalValuePrefix>>,
    local_value_function: bool,
    local_value_reads: usize,
    bare_call_function: bool,
    file: &'a str,
    imported_modules: HashSet<String>,
    build_modules: HashSet<String>,
    type_names: HashSet<String>,
    module_consts: HashSet<String>,
    scopes: Vec<HashMap<String, VarInfo>>,
    warnings: Vec<PhosWarning>,
}

impl<'a> Checker<'a> {
    fn new(file: &'a str) -> Self {
        Self {
            fixes: None,
            capture_module_dot: false,
            editor_module_dot: None,
            local_definitions: None,
            local_definition_overflow: false,
            definition_functions: None,
            definition_imports: None,
            imported_calls: None,
            imported_call_overflow: false,
            bare_call_prefixes: None,
            local_value_prefixes: None,
            local_value_function: false,
            local_value_reads: 0,
            bare_call_function: false,
            file,
            imported_modules: HashSet::new(),
            build_modules: HashSet::new(),
            type_names: HashSet::new(),
            module_consts: HashSet::new(),
            scopes: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn run<'api>(
        &mut self,
        program: &Program,
        mut imports: impl Iterator<Item = Option<&'api crate::codegen::ModuleApi>>,
    ) -> Result<(), PhosError> {
        self.build_modules.clone_from(&program.build_modules);
        self.imported_modules
            .extend(program.build_modules.iter().cloned());
        for imp in &program.imports {
            self.imported_modules.insert(imp.local_name().to_owned());
        }

        // The spelling of a local alias gives no information about what it
        // denotes. Collect the declarations before resolving any dotted path.
        self.type_names
            .extend(program.items.iter().filter_map(|item| {
                let name = match item {
                    Item::TypeAll(t) => &t.name,
                    Item::TypeOne(t) => &t.name,
                    Item::TypeAny(t) => &t.name,
                    Item::TypeNewtype(t) => &t.name,
                    Item::Unit(t) => &t.name,
                    Item::Alias(name, _) => name,
                    Item::Const(_) | Item::Fn(_) => return None,
                };
                Some(name.clone())
            }));
        for import in &program.from_imports {
            let api = imports.next().flatten();
            for symbol in &import.symbols {
                // Source-only lint cannot inspect re-export chains. Preserve
                // ambiguous dots rather than changing a possible type member.
                let name = &symbol.name;
                if api.map_or_else(
                    || self.fixes.is_some() || is_type_name(name),
                    |api| {
                        api.structs.contains(name)
                            || api.empty_structs.contains(name)
                            || api.enums.contains(name)
                            || api.any_types.contains(name)
                            || api.newtypes.contains(name)
                            || api.aliases.contains_key(name)
                            || api.units.declared_names().any(|unit| unit == name)
                            || api.type_info.defined_types.contains_key(name)
                    },
                ) {
                    self.type_names.insert(symbol.local_name().to_owned());
                }
                // Re-exports may change the spelling of a constant (ALPHABET as alphabet).
                if api.map_or_else(
                    || is_const_name(name),
                    |api| api.type_info.const_types.contains_key(name),
                ) {
                    self.module_consts.insert(symbol.local_name().to_owned());
                }
            }
        }
        for import in &program.imports {
            let name = import.local_name();
            if self.type_names.contains(name) && !crate::comptime::is_builtin_build_import(import) {
                return Err(PhosError::new(
                    self.file,
                    import.span,
                    format!("Der Name `{name}` bezeichnet sowohl ein Modul als auch einen Typ."),
                )
                .with_hint("Gib dem Modul mit `as` einen eigenen Namen."));
            }
        }
        // First collect and validate module-level constants (only GROSS + compile-time expressions).
        let mut module_scope: HashMap<String, VarInfo> = HashMap::new();
        for item in &program.items {
            if let Item::Const(c) = item {
                self.validate_module_const_name(&c.name, c.name_span)?;
                if module_scope.contains_key(&c.name) {
                    return Err(PhosError::new(
                        self.file,
                        c.name_span,
                        format!("Konstante `{}` gibt es auf Modulebene schon.", c.name),
                    )
                    .with_hint("Jede Konstante auf Modulebene darf nur einmal angelegt werden."));
                }
                // Only a typed module constant can contain an oversized literal.
                // Its exact signed bounds are checked during type analysis.
                let magnitude = match &c.value {
                    Expr::Unary {
                        op: UnaryOp::Neg,
                        expr,
                        ..
                    } => expr.as_ref(),
                    other => other,
                };
                let kind = c.ty.as_ref().and_then(WideNumberKind::from_type);
                let wide_literal = matches!(magnitude, Expr::WideNumber(..)) && kind.is_some();
                let ratio = kind == Some(WideNumberKind::Rational)
                    && matches!(
                        &c.value,
                        Expr::Binary {
                            op: BinaryOp::Div,
                            ..
                        }
                    );
                if !wide_literal && !ratio {
                    self.check_const_expr(&c.value, &c.name)?;
                }
                self.module_consts.insert(c.name.clone());
                module_scope.insert(
                    c.name.clone(),
                    VarInfo {
                        span: c.name_span,
                        definition_span: None,
                        is_const: true,
                        is_read_borrowed: false,
                        is_mut_borrow: false,
                        is_param: false,
                        used: true,
                        suppress_unused: true,
                    },
                );
            }
        }
        self.module_consts.extend(program.constants.keys().cloned());
        self.scopes.push(module_scope);

        for method in program.contracts.values().flatten() {
            self.check_signature_modules(method)?;
        }
        for item in &program.items {
            match item {
                Item::Const(c) => {
                    if let Some(ty) = &c.ty {
                        self.check_type_modules(ty)?;
                    }
                }
                Item::Alias(_, ty) => self.check_type_modules(ty)?,
                Item::TypeNewtype(t) => {
                    self.check_type_modules(&t.base)?;
                    if let Some(condition) = &t.where_clause {
                        self.check_expr(condition)?;
                    }
                }
                Item::Unit(_) => {}
                Item::TypeAny(t) => {
                    for preset in &t.presets {
                        self.check_expr(&preset.expr)?;
                    }
                }
                Item::TypeAll(s) => self.check_struct(s)?,
                Item::TypeOne(e) => self.check_enum(e)?,
                Item::Fn(f) => self.check_fn(f)?,
            }
        }

        if self.fixes.is_some() {
            for test in &program.tests {
                self.push_scope();
                for stmt in &test.body {
                    self.check_stmt(stmt)?;
                }
                self.pop_scope();
            }
        }
        self.scopes.pop();
        Ok(())
    }

    fn validate_module_const_name(&self, name: &str, span: Span) -> Result<(), PhosError> {
        match classify_name(name) {
            NameKind::Const => Ok(()),
            NameKind::Lower => Err(PhosError::new(
                self.file,
                span,
                format!(
                    "Veränderbare Variable `{name}` auf Modulebene ist nicht erlaubt — auf Modulebene sind nur feste `GROSS`-Konstanten erlaubt."
                ),
            )
            .with_hint(format!(
                "Schreibe den Namen komplett GROSS (z. B. `{} := ...`) oder lege die Variable innerhalb einer Funktion an.",
                name.to_ascii_uppercase()
            ))),
            NameKind::TooShort => Err(self.err_too_short(name, span, "Konstantenname")),
            NameKind::Type => Err(PhosError::new(
                self.file,
                span,
                format!(
                    "Ungültiger Konstantenname `{name}` — Namen mit Groß- und Kleinbuchstaben sind für Typen reserviert."
                ),
            )
            .with_hint(format!(
                "Konstanten auf Modulebene müssen komplett GROSS sein (z. B. `{}`).",
                name.to_ascii_uppercase()
            ))),
            NameKind::Wildcard | NameKind::Invalid => Err(PhosError::new(
                self.file,
                span,
                format!("Ungültiger Konstantenname `{name}` auf Modulebene."),
            )
            .with_hint("Nutze nur Großbuchstaben, Ziffern und `_`, mindestens 2 Zeichen (z. B. `PORT`, `MAX_USERS`).")),
        }
    }

    fn validate_type_name(&self, name: &str, span: Span, role: &str) -> Result<(), PhosError> {
        match classify_name(name) {
            NameKind::Type => Ok(()),
            NameKind::TooShort => Err(PhosError::new(
                self.file,
                span,
                format!("Ein-Buchstaben-{role} `{name}` ist in Phos nicht erlaubt (mindestens 2 Zeichen)."),
            )
            .with_hint("Wähle einen sprechenden Typnamen mit Großbuchstabe am Anfang und mindestens einem Kleinbuchstaben (z. B. `Item`, `User`, `IoErr`).")),
            _ => Err(PhosError::new(
                self.file,
                span,
                format!("Ungültiger {role} `{name}`."),
            )
            .with_hint("Typen und Varianten beginnen mit einem Großbuchstaben, enthalten mindestens einen Kleinbuchstaben und haben mindestens 2 Zeichen (z. B. `HttpServer`, `User`, `Item`).")),
        }
    }

    fn validate_lower_name(
        &self,
        name: &str,
        span: Span,
        role: &str,
        allow_wildcard: bool,
    ) -> Result<(), PhosError> {
        match classify_name(name) {
            NameKind::Lower => Ok(()),
            NameKind::Wildcard if allow_wildcard => Ok(()),
            NameKind::TooShort => Err(self.err_too_short(name, span, role)),
            NameKind::Type => Err(PhosError::new(
                self.file,
                span,
                format!(
                    "Ungültiger {role} `{name}` — Großbuchstabe am Anfang mit Kleinbuchstaben ist für Typen und Varianten reserviert."
                ),
            )
            .with_hint("Schreibe normale Namen kleingeschrieben in `snake_case` (mindestens 2 Zeichen).")),
            NameKind::Const => Err(PhosError::new(
                self.file,
                span,
                format!(
                    "Ungültiger {role} `{name}` — `GROSS`-Namen sind ausschließlich für feste Bindungen reserviert."
                ),
            )
            .with_hint("Schreibe Funktions-, Parameter-, Feld- und Schleifennamen kleingeschrieben (z. B. `count`, `user_id`).")),
            NameKind::Wildcard | NameKind::Invalid => Err(PhosError::new(
                self.file,
                span,
                format!("Ungültiger {role} `{name}`."),
            )
            .with_hint("Normale Namen beginnen mit `a-z` oder `_`, enthalten nur Kleinbuchstaben, Ziffern und `_`, und sind mindestens 2 Zeichen lang.")),
        }
    }

    fn err_too_short(&self, name: &str, span: Span, role: &str) -> PhosError {
        PhosError::new(
            self.file,
            span,
            format!(
                "Ein-Buchstaben-{role} `{name}` ist in Phos nicht erlaubt (mindestens 2 Zeichen)."
            ),
        )
        .with_hint(
            "Wähle einen sprechenden Namen (z. B. `count`, `index`, `value`, `user`, `item`).",
        )
    }

    // Check source paths before type inference can add transitive names.
    fn check_type_modules(&self, ty: &TypeExpr) -> Result<(), PhosError> {
        match ty {
            TypeExpr::Named { path, args, span } => {
                if let [module, member, ..] = path.as_slice()
                    && !crate::copyability::is_std_vec_deque(path)
                {
                    self.require_module(module, member, *span)?;
                }
                for arg in args {
                    self.check_type_modules(arg)?;
                }
            }
            TypeExpr::Optional { inner, .. } => self.check_type_modules(inner)?,
            TypeExpr::FnType { params, ret, .. } => {
                for arg in params {
                    self.check_type_modules(arg)?;
                }
                if let Some(ret) = ret {
                    self.check_type_modules(ret)?;
                }
            }
        }
        Ok(())
    }

    fn require_module(&self, module: &str, member: &str, span: Span) -> Result<(), PhosError> {
        // Valid build constants are already literals after comptime evaluation.
        // An alias here must never resolve to an unrelated module or type.
        if self.build_modules.contains(module) {
            return Err(PhosError::new(
                self.file, span,
                format!("Das eingebaute Modul `build` enthält kein Mitglied `{member}` für diesen Zugriff."),
            ).with_hint(format!("Nutze `{module}:PROFILE`, `{module}:OS` oder `{module}:ARCH` als Build-Konstanten.")));
        }
        if self.imported_modules.contains(module) {
            return Ok(());
        }
        let hint = if module == "build" {
            "Prüfe `import build` und verwende den gebundenen Namen.".to_owned()
        } else if self.lookup(module).is_some()
            || self.module_consts.contains(module)
            || self.type_names.contains(module)
        {
            format!("Verwende `{module}.{member}` für ein Wert- oder Typmitglied.")
        } else {
            "Prüfe den Import und seinen Alias. Einzeln importierte Namen brauchen kein Präfix."
                .into()
        };
        Err(PhosError::new(
            self.file,
            span,
            format!("Kein Modul `{module}` unter diesem Namen importiert."),
        )
        .with_hint(hint))
    }

    fn check_unit_path(&self, unit: Option<&str>, span: Span) -> Result<(), PhosError> {
        if let Some((module, member)) = unit.and_then(|u| u.split_once("::")) {
            self.require_module(module, member, span)?;
        }
        Ok(())
    }

    fn module_dot(&mut self, object: &Expr, field: &str, span: Span) -> Result<bool, PhosError> {
        let Expr::Ident(name, _) = object else {
            return Ok(false);
        };
        if !self.imported_modules.contains(name)
            || self.type_names.contains(name)
            || self.lookup(name).is_some()
            || self.module_consts.contains(name)
        {
            return Ok(false);
        }
        self.report_module_dot(name, field, span)?;
        Ok(true)
    }

    fn report_module_dot(&mut self, name: &str, field: &str, span: Span) -> Result<(), PhosError> {
        let dot = ModuleDot {
            span,
            module: name.to_owned(),
            member: field.to_owned(),
        };
        if let Some(fixes) = &mut self.fixes {
            fixes.push(dot);
            Ok(())
        } else {
            let error = dot.error(self.file);
            if self.capture_module_dot {
                self.editor_module_dot = Some(EditorModuleDot {
                    span: dot.span,
                    module: dot.module,
                    member: dot.member,
                    error: error.clone(),
                });
            }
            Err(error)
        }
    }

    fn check_const_expr(&mut self, expr: &Expr, const_name: &str) -> Result<(), PhosError> {
        match expr {
            Expr::WideNumber(_, span) => Err(PhosError::new(
                self.file,
                *span,
                "Breite Modulkonstanten benötigen einen Typ I256/U256 bis I4096/U4096, BigInt oder Rational.",
            )),
            Expr::Int(_, _) | Expr::Float(_, _) | Expr::Str(_, _) | Expr::Bool(_, _) => Ok(()),
            Expr::Quantity { unit, span, .. } => self.check_unit_path(unit.as_deref(), *span),
            Expr::Embed(..) | Expr::UnitNumber(..) => Ok(()),
            Expr::Format(_, _) if self.fixes.is_some() => Ok(()),
            Expr::Format(values, _) | Expr::List(values, _) => values
                .iter()
                .try_for_each(|e| self.check_const_expr(e, const_name)),
            Expr::Map(pairs, _) => pairs.iter().try_for_each(|(k, v)| {
                self.check_const_expr(k, const_name)?;
                self.check_const_expr(v, const_name)
            }),
            Expr::Cast(expr, _)
            | Expr::UnitWrap(_, expr, _)
            | Expr::UnitRaw(expr, _)
            | Expr::Convert(expr, ..)
            | Expr::Unary { expr, .. } => self.check_const_expr(expr, const_name),
            Expr::Binary { left, right, .. } => {
                self.check_const_expr(left, const_name)?;
                self.check_const_expr(right, const_name)
            }
            Expr::Ident(name, span) => {
                if is_const_name(name) && self.module_consts.contains(name) {
                    Ok(())
                } else {
                    Err(PhosError::new(
                        self.file,
                        *span,
                        format!(
                            "Konstante `{const_name}` darf auf Modulebene nur bekannte `GROSS`-Konstanten verwenden (gefunden: `{name}`)."
                        ),
                    )
                    .with_hint("Erlaubt sind Literale, einfache Arithmetik (`1024 * 64`) und zuvor definierte `GROSS`-Konstanten."))
                }
            }
            Expr::ModuleAccess {
                module,
                member,
                span,
            } => {
                self.require_module(module, member, *span)?;
                if is_const_name(member) {
                    Ok(())
                } else {
                    Err(PhosError::new(
                        self.file,
                        *span,
                        format!(
                            "Konstante `{const_name}` darf auf Modulebene nur feste `GROSS`-Konstanten importieren (gefunden: `{member}`)."
                        ),
                    ))
                }
            }
            Expr::Field {
                object,
                field,
                span,
                ..
            } => {
                if self.module_dot(object, field, *span)? && is_const_name(field) {
                    Ok(())
                } else {
                    Err(self.err_non_const_expr(const_name, *span))
                }
            }
            _ => Err(self.err_non_const_expr(const_name, expr.span())),
        }
    }

    fn err_non_const_expr(&self, const_name: &str, span: Span) -> PhosError {
        PhosError::new(
            self.file,
            span,
            format!(
                "Konstante `{const_name}` auf Modulebene benötigt einen Compile-Time-Wert (Laufzeit-Aufrufe sind auf Modulebene nicht erlaubt)."
            ),
        )
        .with_hint("Erlaubt sind Literale (`8080`, `\"127.0.0.1\"`, `true`), einfache Arithmetik (`1024 * 64`) und andere `GROSS`-Konstanten.")
    }

    fn check_struct(&mut self, s: &TypeAllDecl) -> Result<(), PhosError> {
        self.validate_type_name(&s.name, s.name_span, "Struct-Name")?;
        for g in &s.generics {
            self.validate_type_name(g, s.name_span, "Typparameter")?;
        }
        for f in &s.fields {
            self.check_type_modules(&f.ty)?;
            self.validate_lower_name(&f.name, f.span, "Feldname", false)?;
            if let Some(value) = &f.default {
                self.check_expr(value)?;
            }
        }
        if !s.where_clauses.is_empty() {
            self.push_scope();
            for f in &s.fields {
                self.bind_implicit(&f.name, f.span);
            }
            for condition in &s.where_clauses {
                self.check_expr(condition)?;
            }
            self.pop_scope();
        }
        Ok(())
    }

    fn check_enum(&mut self, e: &TypeOneDecl) -> Result<(), PhosError> {
        self.validate_type_name(&e.name, e.name_span, "Enum-Name")?;
        for g in &e.generics {
            self.validate_type_name(g, e.name_span, "Typparameter")?;
        }
        for from in &e.from_errors {
            self.check_type_modules(&from.ty)?;
        }
        for v in &e.variants {
            self.validate_type_name(&v.name, v.span, "Varianten-Name")?;
            for f in &v.fields {
                self.check_type_modules(&f.ty)?;
                if let Some(value) = &f.default {
                    self.check_expr(value)?;
                }
                self.validate_lower_name(&f.name, f.span, "Feldname", false)?;
            }
        }
        Ok(())
    }

    fn check_signature_modules(&self, f: &FnDecl) -> Result<(), PhosError> {
        if let Some([module, name]) = f.receiver.as_deref() {
            self.require_module(module, name, f.span)?;
        }
        if let Some(ret) = &f.ret {
            self.check_type_modules(&ret.ty)?;
        }
        for p in &f.params {
            if let Some(ty) = &p.ty {
                self.check_type_modules(ty)?;
            }
        }
        Ok(())
    }

    fn check_fn(&mut self, f: &FnDecl) -> Result<(), PhosError> {
        self.check_signature_modules(f)?;
        if let Some(recv) = f.receiver.as_ref().and_then(|path| path.last()) {
            self.validate_type_name(recv, f.span, "Typname")?;
        }
        if f.name != "__before_free__" {
            self.validate_lower_name(&f.name, f.name_span, "Funktionsname", false)?;
        }
        for g in &f.generics {
            self.validate_type_name(g.split(':').next().unwrap(), f.name_span, "Typparameter")?;
        }

        self.push_scope();
        for p in &f.params {
            if p.is_self {
                let is_read_borrowed =
                    !matches!(p.attach, Some(AttachKind::Mut | AttachKind::Take));
                self.scopes.last_mut().unwrap().insert(
                    "self".to_string(),
                    VarInfo {
                        span: p.span,
                        definition_span: None,
                        is_const: false,
                        is_read_borrowed,
                        is_mut_borrow: p.attach == Some(AttachKind::Mut),
                        is_param: true,
                        used: true,
                        suppress_unused: true,
                    },
                );
            } else {
                self.validate_lower_name(&p.name, p.span, "Parametername", true)?;
                if p.name != "_" {
                    self.check_no_shadowing(&p.name, p.span)?;
                    let is_read_borrowed = param_pass_mode(p) == ParamPass::BorrowRead;
                    self.scopes.last_mut().unwrap().insert(
                        p.name.clone(),
                        VarInfo {
                            span: p.span,
                            definition_span: p
                                .name_span
                                .filter(|_| is_lower_name(&p.name) && !p.name.starts_with("__")),
                            is_const: false,
                            is_read_borrowed,
                            is_mut_borrow: p.attach == Some(AttachKind::Mut),
                            is_param: true,
                            used: false,
                            suppress_unused: p.name.starts_with('_'),
                        },
                    );
                }
            }
        }

        let previous_bare_function = self.bare_call_function;
        let previous_local_value_function = self.local_value_function;
        self.local_value_function = self.local_value_prefixes.is_some() && !f.name.starts_with('_');
        self.bare_call_function = self.bare_call_prefixes.is_some() && !f.name.starts_with('_');
        let result = f.body.iter().try_for_each(|stmt| self.check_stmt(stmt));
        self.bare_call_function = previous_bare_function;
        self.local_value_function = previous_local_value_function;
        result?;

        self.pop_scope();
        Ok(())
    }

    fn bind_implicit(&mut self, name: &str, span: Span) {
        self.scopes.last_mut().unwrap().insert(
            name.to_owned(),
            VarInfo {
                span,
                definition_span: None,
                is_const: false,
                is_read_borrowed: false,
                is_mut_borrow: false,
                is_param: false,
                used: false,
                suppress_unused: true,
            },
        );
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        if let Some(scope) = self.scopes.pop() {
            for (name, info) in scope {
                if !info.used && !info.suppress_unused && !info.is_param {
                    self.warnings.push(PhosWarning {
                        file: self.file.to_string(),
                        span: info.span,
                        message: format!("Ungenutzte Variable `{name}`."),
                        hint: Some(format!(
                            "Entferne `{name}` oder stelle ein `_` voran (`_{name}`), wenn sie absichtlich ungenutzt bleibt."
                        )),
                    });
                }
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<&VarInfo> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn mark_used(&mut self, name: &str) {
        for s in self.scopes.iter_mut().rev() {
            if let Some(info) = s.get_mut(name) {
                info.used = true;
                return;
            }
        }
    }

    fn check_no_shadowing(&self, name: &str, span: Span) -> Result<(), PhosError> {
        if self.lookup(name).is_some() {
            return Err(
                PhosError::new(self.file, span, format!("Name `{name}` gibt es schon.")).with_hint(
                    format!("Ändern mit `{name} = ...` oder einen neuen Namen wählen."),
                ),
            );
        }
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &Stmt) -> Result<(), PhosError> {
        match stmt {
            Stmt::With { name, span, body } => {
                self.mark_used(name);
                crate::object_blocks::check_with(
                    name,
                    self.lookup(name)
                        .is_some_and(|v| v.is_const || v.is_read_borrowed),
                    self.file,
                    *span,
                )?;
                crate::object_blocks::visit_entries(body, &mut |e| self.check_expr(e))
            }
            Stmt::Extern { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => Ok(()),
            Stmt::Bind {
                name,
                name_span,
                ty,
                value,
                ..
            } => {
                if let Some(ty) = ty {
                    self.check_type_modules(ty)?;
                }
                // Evaluate RHS before introducing the new binding.
                self.check_expr(value)?;
                self.record_bare_call_prefix(value);
                self.record_local_value_prefix(value);

                if name == "_" {
                    return Ok(());
                }

                let is_const = match classify_name(name) {
                    NameKind::Const => true,
                    NameKind::Lower => false,
                    NameKind::TooShort => {
                        return Err(self.err_too_short(name, *name_span, "Variablenname"));
                    }
                    NameKind::Type => {
                        return Err(PhosError::new(
                            self.file,
                            *name_span,
                            format!(
                                "Ungültiger Variablenname `{name}` — Großbuchstabe am Anfang mit Kleinbuchstaben ist für Typen und Varianten reserviert."
                            ),
                        )
                        .with_hint("Nutze `GROSS` für feste Werte (z. B. `MAX_USERS`) oder `klein` für änderbare Variablen (z. B. `max_users`)."));
                    }
                    NameKind::Wildcard | NameKind::Invalid => {
                        return Err(PhosError::new(
                            self.file,
                            *name_span,
                            format!("Ungültiger Variablenname `{name}`."),
                        )
                        .with_hint("Nutze `GROSS` für feste Werte (`LIMIT`) oder `klein` für änderbare Variablen (`count`), mindestens 2 Zeichen."));
                    }
                };

                self.check_no_shadowing(name, *name_span)?;
                self.scopes.last_mut().unwrap().insert(
                    name.clone(),
                    VarInfo {
                        span: *name_span,
                        definition_span: Some(*name_span),
                        is_const,
                        is_read_borrowed: false,
                        is_mut_borrow: false,
                        is_param: false,
                        used: false,
                        suppress_unused: name.starts_with('_'),
                    },
                );
                Ok(())
            }
            Stmt::Assign {
                target,
                ty,
                value,
                span,
            } => {
                self.check_expr(value)?;
                if ty.is_some() {
                    return Err(PhosError::new(
                        self.file,
                        *span,
                        "Typangabe bei `=` ist nicht erlaubt — `=` ändert nur bestehende Variablen.",
                    )
                    .with_hint("Zum Anlegen einer neuen Variable nutze `:=` (z. B. `small u8 := 0`)."));
                }
                self.check_mutation_target(target, *span)?;
                // Record a plain local assignment only after the actual
                // mutation check succeeds. Do not mark the target used.
                if let Expr::Ident(name, span) = target {
                    self.record_local_occurrence(name, *span, true);
                }
                if self.local_value_prefixes.is_some() && self.local_value_function {
                    let valid_target = matches!(target,Expr::Ident(name,_) if self.lookup(name).is_some_and(|info| !info.is_param && !info.is_const && !info.is_read_borrowed && !info.is_mut_borrow && info.definition_span.is_some()));
                    if valid_target {
                        self.record_local_value_prefix(value);
                    } else {
                        self.local_value_prefixes = None;
                    }
                }
                Ok(())
            }
            Stmt::CompoundAssign {
                target,
                value,
                span,
                ..
            } => {
                self.check_expr(value)?;
                self.check_mutation_target(target, *span)
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    self.check_expr(v)?;
                    self.record_bare_call_prefix(v);
                    self.record_local_value_prefix(v);
                }
                Ok(())
            }
            Stmt::ComptimeIf {
                branches,
                else_body,
                ..
            }
            | Stmt::If {
                branches,
                else_body,
                ..
            } => {
                for (cond, body) in branches {
                    self.check_expr(cond)?;
                    self.push_scope();
                    for s in body {
                        self.check_stmt(s)?;
                    }
                    self.pop_scope();
                }
                if let Some(eb) = else_body {
                    self.push_scope();
                    for s in eb {
                        self.check_stmt(s)?;
                    }
                    self.pop_scope();
                }
                Ok(())
            }
            Stmt::While { cond, body, .. } => {
                self.check_expr(cond)?;
                self.push_scope();
                for s in body {
                    self.check_stmt(s)?;
                }
                self.pop_scope();
                Ok(())
            }
            Stmt::For {
                var,
                var_span,
                second,
                iter,
                body,
                ..
            } => {
                self.check_expr(iter)?;
                self.push_scope();
                for var in std::iter::once(var).chain(second) {
                    self.validate_lower_name(var, *var_span, "Schleifenvariable", true)?;
                    if var != "_" {
                        self.check_no_shadowing(var, *var_span)?;
                        self.scopes.last_mut().unwrap().insert(
                            var.clone(),
                            VarInfo {
                                span: *var_span,
                                definition_span: None,
                                is_const: false,
                                is_read_borrowed: false,
                                is_mut_borrow: false,
                                is_param: false,
                                used: false,
                                suppress_unused: var.starts_with('_'),
                            },
                        );
                    }
                }
                for s in body {
                    self.check_stmt(s)?;
                }
                self.pop_scope();
                Ok(())
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let is_mut = matches!(
                    scrutinee,
                    Some(Expr::Attach {
                        kind: AttachKind::Mut,
                        ..
                    })
                );
                if let Some(e) = scrutinee {
                    self.check_expr(e)?;
                }
                for arm in arms {
                    self.check_match_arm(arm, is_mut)?;
                }
                Ok(())
            }
            Stmt::Start { tasks, .. } | Stmt::Wait { tasks, .. } => {
                for task in tasks {
                    self.check_stmt(task)?;
                }
                Ok(())
            }
            Stmt::Drop { expr, .. } => self.check_expr(expr),
            Stmt::Expr { expr, .. } => {
                self.check_expr(expr)?;
                self.record_bare_call_prefix(expr);
                Ok(())
            }
        }
    }

    fn check_match_arm(&mut self, arm: &MatchArm, is_mut_borrow: bool) -> Result<(), PhosError> {
        self.push_scope();
        self.bind_pattern(&arm.pattern, is_mut_borrow)?;
        match &arm.body {
            MatchBody::Expr(e) => self.check_expr(e)?,
            MatchBody::Block(stmts) => {
                for s in stmts {
                    self.check_stmt(s)?;
                }
            }
        }
        self.pop_scope();
        Ok(())
    }

    fn bind_pattern(&mut self, pat: &Pattern, is_mut_borrow: bool) -> Result<(), PhosError> {
        match pat {
            Pattern::Condition(e) => self.check_expr(e),
            Pattern::Wildcard(_) | Pattern::Int(_, _) | Pattern::Str(_, _) => Ok(()),
            Pattern::Ident(name, span) => {
                self.validate_lower_name(name, *span, "Muster-Variable", false)?;
                self.check_no_shadowing(name, *span)?;
                self.scopes.last_mut().unwrap().insert(
                    name.clone(),
                    VarInfo {
                        span: *span,
                        definition_span: None,
                        is_const: false,
                        is_read_borrowed: false,
                        is_mut_borrow,
                        is_param: false,
                        used: false,
                        suppress_unused: name.starts_with('_'),
                    },
                );
                Ok(())
            }
            Pattern::Variant {
                path,
                dotted_prefix,
                bindings,
                span,
            } => {
                if let [root, member, ..] = path.as_slice() {
                    let builtin = matches!(
                        (root.as_str(), member.as_str(), bindings.len()),
                        ("Result", "Ok" | "Err", 1) | ("Option", "Some", 1) | ("Option", "None", 0)
                    );
                    let regular_module =
                        self.imported_modules.contains(root) && !self.build_modules.contains(root);
                    let type_member = path.len() == 2
                        && (self.type_names.contains(root) || (builtin && !regular_module));
                    match dotted_prefix {
                        Some(_) if type_member => {}
                        // A source-only fix cannot choose between a built-in
                        // pattern and a member of the identically named module.
                        Some(_) if builtin && self.fixes.is_some() => {}
                        Some(prefix) if self.imported_modules.contains(root) => {
                            self.report_module_dot(root, member, *prefix)?;
                        }
                        _ => self.require_module(root, member, *span)?,
                    }
                }
                for b in bindings {
                    self.bind_pattern(b, is_mut_borrow)?;
                }
                Ok(())
            }
        }
    }

    fn check_mutation_target(&mut self, target: &Expr, stmt_span: Span) -> Result<(), PhosError> {
        let mut is_field_or_index = false;
        let mut cur = target;
        loop {
            match cur {
                Expr::Field {
                    object,
                    field,
                    span,
                    ..
                } => {
                    if self.fixes.is_none() {
                        self.module_dot(object, field, *span)?;
                    }
                    is_field_or_index = true;
                    cur = object;
                }
                Expr::Index { object, index, .. } => {
                    is_field_or_index = true;
                    self.check_expr(index)?;
                    cur = object;
                }
                Expr::ModuleAccess {
                    module,
                    member,
                    span,
                } => {
                    return Err(PhosError::new(
                        self.file,
                        *span,
                        format!("Feste Konstante `{module}:{member}` kann nicht geändert werden."),
                    )
                    .with_hint(
                        "Konstanten auf Modulebene (`GROSS` mit `:=`) sind unveränderbar.",
                    ));
                }
                Expr::Ident(name, nspan) => {
                    let info = self.lookup(name).cloned();
                    match info {
                        None => {
                            if is_const_name(name) {
                                return Err(PhosError::new(
                                    self.file,
                                    *nspan,
                                    format!("Unbekannte Konstante `{name}` — zum Anlegen `:=` nutzen."),
                                )
                                .with_hint(format!(
                                    "Feste Bindungen werden mit `{name} := ...` angelegt und können danach nicht geändert werden."
                                )));
                            }
                            return Err(PhosError::new(
                                self.file,
                                *nspan,
                                format!("Unbekannte Variable `{name}` — zum Anlegen `:=` nutzen."),
                            )
                            .with_hint(format!(
                                "Wenn du `{name}` neu anlegen willst, schreibe `{name} := ...` (oder prüfe auf Tippfehler)."
                            )));
                        }
                        Some(v) if v.is_const => {
                            return Err(PhosError::new(
                                self.file,
                                stmt_span,
                                format!("Feste Bindung `{name}` (`GROSS`) kann nicht geändert werden."),
                            )
                            .with_hint(format!(
                                "Feste `GROSS`-Bindungen (`{name} := ...`) sind vollständig unveränderbar — nutze einen kleingeschriebenen Namen, wenn er änderbar sein soll."
                            )));
                        }
                        Some(v) if v.is_read_borrowed => {
                            return Err(PhosError::new(
                                self.file,
                                stmt_span,
                                format!(
                                    "Geliehener Parameter `{name}` ist nur lesend ausgeliehen und kann nicht geändert werden. Verwende bei Methoden für den Empfänger `self!mut`."
                                ),
                            )
                            .with_hint("Deklariere den Parameter mit `!mut` oder `!take`, wenn er geändert werden soll."));
                        }
                        Some(v) => {
                            if is_field_or_index || v.is_mut_borrow {
                                self.mark_used(name);
                            }
                            return Ok(());
                        }
                    }
                }
                _ => {
                    return Err(PhosError::new(
                        self.file,
                        stmt_span,
                        "Ungültiges Zuweisungsziel.",
                    ));
                }
            }
        }
    }

    fn check_mut_attach(&mut self, expr: &Expr, span: Span) -> Result<(), PhosError> {
        let mut cur = expr;
        loop {
            match cur {
                Expr::Field { object, .. } | Expr::Index { object, .. } => cur = object,
                Expr::ModuleAccess { module, member, .. } => {
                    return Err(PhosError::new(
                        self.file,
                        span,
                        format!(
                            "Feste Konstante `{module}:{member}` kann nicht mit `!mut` ausgeliehen werden."
                        ),
                    )
                    .with_hint("Nur kleingeschriebene Variablen sind änderbar und dürfen mit `!mut` übergeben werden."));
                }
                Expr::Ident(name, _) => {
                    if let Some(info) = self.lookup(name) {
                        if info.is_const {
                            return Err(PhosError::new(
                                self.file,
                                span,
                                format!(
                                    "Feste Bindung `{name}` (`GROSS`) kann nicht mit `!mut` ausgeliehen werden."
                                ),
                            )
                            .with_hint("Nur kleingeschriebene Variablen sind änderbar und dürfen mit `!mut` übergeben werden."));
                        }
                        if info.is_read_borrowed {
                            return Err(PhosError::new(
                                self.file,
                                span,
                                format!(
                                    "Geliehener Parameter `{name}` kann nicht mit `!mut` ausgeliehen werden."
                                ),
                            )
                            .with_hint("Deklariere den Parameter mit `!mut` oder `!take`."));
                        }
                    } else if is_const_name(name) {
                        return Err(PhosError::new(
                            self.file,
                            span,
                            format!(
                                "Feste Bindung `{name}` (`GROSS`) kann nicht mit `!mut` ausgeliehen werden."
                            ),
                        )
                        .with_hint("Nur kleingeschriebene Variablen sind änderbar und dürfen mit `!mut` übergeben werden."));
                    }
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
    }

    fn record_local_occurrence(&mut self, name: &str, span: Span, assignment: bool) {
        // A separate budget, never enabling or changing the navigation
        // collector. The original completion contract also bounded actual
        // local operands across an otherwise eligible document.
        if self.local_value_prefixes.is_some()
            && self.local_value_function
            && direct_definition_function_name(name)
            && self.lookup(name).is_some_and(|binding| {
                binding.definition_span.is_some() && (!assignment || !binding.is_param)
            })
        {
            if self.local_value_reads == MAX_LOCAL_DEFINITIONS {
                self.local_value_prefixes = None;
            } else {
                self.local_value_reads += 1;
            }
        }
        if self.local_definitions.is_some()
            && let Some(declaration_span) = self
                .lookup(name)
                // Parameter reads have exact provenance, but parameter
                // assignment targets are outside this narrow write scope.
                .filter(|binding| !assignment || !binding.is_param)
                .and_then(|binding| binding.definition_span)
        {
            self.push_definition(name, span, declaration_span, DefinitionKind::Local, None);
        }
    }

    fn push_definition(
        &mut self,
        name: &str,
        span: Span,
        declaration_span: Span,
        kind: DefinitionKind,
        call: Option<DirectCallSpans>,
    ) {
        let Some(facts) = self.local_definitions.as_mut() else {
            return;
        };
        if facts.len() == MAX_LOCAL_DEFINITIONS {
            self.local_definition_overflow = true;
        } else {
            facts.push(LocalDefinition {
                name: name.into(),
                occurrence_span: span,
                declaration_span,
                kind,
                call,
            });
        }
    }

    fn record_local_value_prefix(&mut self, expr: &Expr) {
        if self.local_value_prefixes.is_none() || !self.local_value_function {
            return;
        }
        let Expr::Ident(name, span) = expr else {
            return;
        };
        if !direct_definition_function_name(name) {
            return;
        }
        let ordinary = |info: &VarInfo| {
            !info.is_const
                && (info.is_param || (!info.is_read_borrowed && !info.is_mut_borrow))
                && info.definition_span.is_some()
        };
        if self.lookup(name).is_some_and(|info| !ordinary(info)) {
            return;
        }
        let mut candidates = Vec::<(String, Span)>::new();
        for (candidate, info) in self.scopes.iter().flat_map(|scope| scope.iter()) {
            if candidate == name
                || !candidate.starts_with(name)
                || !direct_definition_function_name(candidate)
                || !ordinary(info)
            {
                continue;
            }
            let Some(declaration) = info.definition_span else {
                continue;
            };
            if !self
                .lookup(candidate)
                .is_some_and(|active| active.definition_span == Some(declaration))
                || candidates.iter().any(|(existing, _)| existing == candidate)
                || candidates.len() == MAX_LOCAL_DEFINITIONS
            {
                return;
            }
            candidates.push((candidate.clone(), declaration));
        }
        candidates.sort_by(|a, b| a.0.cmp(&b.0));
        let facts = self
            .local_value_prefixes
            .as_mut()
            .expect("enabled collector");
        if facts.len() == MAX_LOCAL_DEFINITIONS {
            self.local_value_prefixes = None;
        } else {
            facts.push(LocalValuePrefix {
                name: name.clone(),
                span: *span,
                candidates,
            });
        }
    }

    // Called only for a checked entire RHS/return/expression statement,
    // before introducing a new binding. No speculative lexical scan.
    fn record_bare_call_prefix(&mut self, expr: &Expr) {
        if self.bare_call_prefixes.is_none() || !self.bare_call_function || !bare_call_shape(expr) {
            return;
        }
        let Expr::Call { callee, args, .. } = expr else {
            return;
        };
        let Expr::Ident(name, span) = callee.as_ref() else {
            return;
        };
        if !direct_definition_function_name(name) || self.lookup(name).is_some() {
            return;
        }
        let mut shadows = Vec::new();
        for candidate in self.scopes.iter().flat_map(|scope| scope.keys()) {
            if candidate.starts_with(name) && !shadows.contains(candidate) {
                if shadows.len() == MAX_LOCAL_DEFINITIONS {
                    return;
                }
                shadows.push(candidate.clone());
            }
        }
        shadows.sort();
        let facts = self.bare_call_prefixes.as_mut().expect("enabled collector");
        if facts.len() == MAX_LOCAL_DEFINITIONS {
            self.bare_call_prefixes = None;
        } else {
            facts.push(BareCallPrefix {
                name: name.clone(),
                span: *span,
                arity: args.len(),
                shadows,
            });
        }
    }

    fn record_direct_call(&mut self, callee: &Expr, args: &[CallArg], call_span: Span) {
        if self.local_definitions.is_none() {
            return;
        }
        let Expr::Ident(name, span) = callee else {
            self.local_definitions = None;
            return;
        };
        let Some((declaration_span, arity)) = self
            .definition_functions
            .as_ref()
            .and_then(|functions| functions.get(name))
            .copied()
        else {
            self.local_definitions = None;
            return;
        };
        if !direct_definition_function_name(name)
            || self.lookup(name).is_some()
            || arity != args.len()
            || args.iter().any(|arg| arg.name.is_some())
        {
            self.local_definitions = None;
            return;
        }
        self.push_definition(
            name,
            *span,
            declaration_span,
            DefinitionKind::Function,
            Some(DirectCallSpans {
                call_span,
                argument_spans: args.iter().map(|arg| arg.span).collect(),
            }),
        );
    }

    fn record_imported_call(&mut self, callee: &Expr, args: &[CallArg], call_span: Span) {
        if self.imported_calls.is_none() {
            return;
        }
        let Some(imports) = self.definition_imports.as_ref() else {
            self.imported_calls = None;
            return;
        };
        let fact = match callee {
            Expr::Ident(name, span)
                if self.lookup(name).is_none() && direct_definition_function_name(name) =>
            {
                if imports.symbols.contains(name) {
                    Some(ImportedCallSite {
                        module: None,
                        name: name.clone(),
                        span: *span,
                        arity: args.len(),
                        call_span,
                        argument_spans: args.iter().map(|arg| arg.span).collect(),
                    })
                } else if self
                    .definition_functions
                    .as_ref()
                    .and_then(|f| f.get(name))
                    .is_some_and(|(_, arity)| *arity == args.len())
                    && args.iter().all(|arg| arg.name.is_none())
                {
                    // Local calls in an importing document do not establish
                    // imported provider evidence.
                    return;
                } else {
                    None
                }
            }
            Expr::ModuleAccess {
                module,
                member,
                span,
            } if imports.modules.contains(module)
                && self.lookup(module).is_none()
                && direct_definition_function_name(member) =>
            {
                Some(ImportedCallSite {
                    module: Some(module.clone()),
                    name: member.clone(),
                    span: *span,
                    arity: args.len(),
                    call_span,
                    argument_spans: args.iter().map(|arg| arg.span).collect(),
                })
            }
            _ => None,
        };
        let Some(fact) = fact.filter(|_| args.iter().all(|arg| arg.name.is_none())) else {
            self.imported_calls = None;
            return;
        };
        let facts = self.imported_calls.as_mut().expect("checked above");
        if facts.len() == MAX_LOCAL_DEFINITIONS {
            self.imported_call_overflow = true;
        } else {
            facts.push(fact);
        }
    }

    fn check_expr(&mut self, expr: &Expr) -> Result<(), PhosError> {
        match expr {
            Expr::Int(_, _) | Expr::Float(_, _) | Expr::Str(_, _) | Expr::Bool(_, _) => Ok(()),
            Expr::Ident(name, span) => {
                self.record_local_occurrence(name, *span, false);
                self.mark_used(name);
                Ok(())
            }
            Expr::Quantity { unit, span, .. } => self.check_unit_path(unit.as_deref(), *span),
            Expr::UnitNumber(..) | Expr::Embed(..) => Ok(()),
            Expr::Cast(e, _)
            | Expr::UnitWrap(_, e, _)
            | Expr::UnitRaw(e, _)
            | Expr::Convert(e, ..) => self.check_expr(e),
            // Never rewrite inside a string, even when the location is known.
            Expr::Format(_, _) if self.fixes.is_some() => Ok(()),
            Expr::Format(xs, _) => {
                for e in xs {
                    self.check_expr(e)?;
                }
                Ok(())
            }
            Expr::Map(pairs, _) => {
                for (k, v) in pairs {
                    self.check_expr(k)?;
                    self.check_expr(v)?;
                }
                Ok(())
            }
            Expr::Object { head, body, .. } => {
                self.check_expr(head)?;
                crate::object_blocks::visit_entries(body, &mut |e| self.check_expr(e))
            }
            Expr::OrMatch {
                expr,
                err_name,
                arms,
                span,
            } => {
                self.check_expr(expr)?;
                self.push_scope();
                if let Some(err_name) = err_name {
                    self.bind_implicit(err_name, *span);
                }
                for arm in arms {
                    self.check_match_arm(arm, false)?;
                }
                self.pop_scope();
                Ok(())
            }
            Expr::List(items, _) => {
                for item in items {
                    self.check_expr(item)?;
                }
                Ok(())
            }
            Expr::ModuleAccess {
                module,
                member,
                span,
            } => self.require_module(module, member, *span),
            Expr::Field {
                object,
                field,
                span,
                ..
            } => {
                self.module_dot(object, field, *span)?;
                self.check_expr(object)
            }
            Expr::Call { callee, args, span } => {
                self.record_direct_call(callee, args, *span);
                self.record_imported_call(callee, args, *span);
                self.check_expr(callee)?;
                for arg in args {
                    self.check_expr(&arg.value)?;
                }
                Ok(())
            }
            Expr::Index { object, index, .. } => {
                self.check_expr(object)?;
                self.check_expr(index)
            }
            Expr::Range { start, end, .. } => {
                self.check_expr(start)?;
                self.check_expr(end)
            }
            Expr::Unary { expr, .. } => self.check_expr(expr),
            Expr::Binary { left, right, .. } => {
                self.check_expr(left)?;
                self.check_expr(right)
            }
            Expr::OrElse { expr, fallback, .. } => {
                self.check_expr(expr)?;
                self.check_expr(fallback)
            }
            Expr::Try { expr, .. } => self.check_expr(expr),
            Expr::Attach { expr, kind, span } => {
                self.check_expr(expr)?;
                if *kind == AttachKind::Mut {
                    self.check_mut_attach(expr, *span)?;
                }
                Ok(())
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let is_mut = matches!(
                    scrutinee.as_deref(),
                    Some(Expr::Attach {
                        kind: AttachKind::Mut,
                        ..
                    })
                );
                if let Some(e) = scrutinee {
                    self.check_expr(e)?;
                }
                for arm in arms {
                    self.check_match_arm(arm, is_mut)?;
                }
                Ok(())
            }
            Expr::If {
                branches,
                else_body,
                ..
            } => {
                for (cond, body) in branches {
                    self.check_expr(cond)?;
                    self.push_scope();
                    for s in body {
                        self.check_stmt(s)?;
                    }
                    self.pop_scope();
                }
                self.push_scope();
                for s in else_body {
                    self.check_stmt(s)?;
                }
                self.pop_scope();
                Ok(())
            }
            Expr::WideNumber(..) => Ok(()),
            Expr::ForeignBlock { inputs, ret, .. } => {
                if let Some(ty) = ret {
                    self.check_type_modules(ty)?;
                }
                for inp in inputs {
                    self.check_expr(inp)?;
                }
                Ok(())
            }
        }
    }
}
