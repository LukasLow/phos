use crate::ast::*;
use crate::span::{PhosError, Span};
use std::collections::HashSet;

/// Native Rust size optimization, independent of the language profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeOptimization {
    S,
    Z,
}

impl SizeOptimization {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "s" => Some(Self::S),
            "z" => Some(Self::Z),
            _ => None,
        }
    }

    pub fn level(self) -> &'static str {
        match self {
            Self::S => "s",
            Self::Z => "z",
        }
    }

    pub(crate) fn rustc_flag(self) -> &'static str {
        match self {
            Self::S => "-Copt-level=s",
            Self::Z => "-Copt-level=z",
        }
    }
}

/// Native Rust link-time optimization for a Prod executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeLto {
    Off,
    Thin,
}

impl NativeLto {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "thin" => Some(Self::Thin),
            _ => None,
        }
    }

    pub(crate) fn rustc_flag(self) -> &'static str {
        match self {
            Self::Off => "-Clto=off",
            Self::Thin => "-Clto=thin",
        }
    }
}

/// Compile-time build context backing the built-in `import build` module
/// (`build:PROFILE`, `build:OS`, `build:ARCH`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildContext {
    pub profile: String,
    pub os: String,
    pub arch: String,
    /// Backend-only switch; does not change build:PROFILE or the frontend key.
    pub lto: Option<NativeLto>,
    pub size_optimization: Option<SizeOptimization>,
}

impl BuildContext {
    pub fn host_os() -> String {
        match std::env::consts::OS {
            "macos" => "macos".to_string(),
            "linux" => "linux".to_string(),
            "windows" => "windows".to_string(),
            "ios" => "ios".to_string(),
            "android" => "android".to_string(),
            other if other.starts_with("wasm") => "wasm".to_string(),
            other => other.to_string(),
        }
    }

    pub fn host_arch() -> String {
        match std::env::consts::ARCH {
            "aarch64" => "arm64".to_string(),
            "x86_64" => "x86_64".to_string(),
            "wasm32" => "wasm32".to_string(),
            "wasm64" => "wasm64".to_string(),
            "riscv64" => "riscv64".to_string(),
            other => other.to_string(),
        }
    }

    pub fn for_host(profile: impl Into<String>) -> Self {
        Self {
            profile: profile.into(),
            os: Self::host_os(),
            arch: Self::host_arch(),
            lto: None,
            size_optimization: None,
        }
    }

    pub(crate) fn cache_dir_name(&self) -> String {
        match self.profile.as_str() {
            "dev" | "prod" => self.profile.clone(),
            other => format!("profile-{}", crate::cache::hash_hex(&[other.as_bytes()])),
        }
    }

    pub fn dev() -> Self {
        Self::for_host("dev")
    }

    pub fn prod() -> Self {
        Self::for_host("prod")
    }

    pub fn with_profile(mut self, profile: impl Into<String>) -> Self {
        self.profile = profile.into();
        self
    }

    pub fn with_os(mut self, os: impl Into<String>) -> Self {
        self.os = os.into();
        self
    }

    pub fn with_arch(mut self, arch: impl Into<String>) -> Self {
        self.arch = arch.into();
        self
    }

    /// Stable component included in all compiler cache keys.
    pub fn cache_key(&self) -> String {
        // Earlier compilers could emit a module call instead of a method for the same source.
        let base = format!(
            "ctx:strict-members-v4:{}:{}:{}",
            self.profile, self.os, self.arch
        );
        match self.size_optimization {
            Some(opt) => format!("{base}:opt-{}", opt.level()),
            None => base,
        }
    }
}

pub fn is_builtin_build_import(imp: &ImportDecl) -> bool {
    imp.path.is_bare() && imp.path.segments == ["build"]
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ComptimeVal {
    Str(String),
    Bool(bool),
}

/// Evaluates all top-level and function-level `comptime if` blocks in `program`,
/// removes inactive branches completely, and replaces `build:PROFILE`, `build:OS`,
/// and `build:ARCH` expressions with compile-time string literals.
pub fn evaluate_program(
    program: &mut Program,
    ctx: &BuildContext,
    file: &str,
) -> Result<(), PhosError> {
    let build_names = &mut program.build_modules;
    build_names.extend(build_bindings(&program.imports));

    let top_ifs = std::mem::take(&mut program.comptime_ifs);
    for cif in top_ifs {
        eval_top_comptime_if(
            cif,
            ctx,
            file,
            build_names,
            &mut program.imports,
            &mut program.from_imports,
            &mut program.items,
        )?;
    }

    // Resolve conflicts while both regular and built-in imports are visible.
    let mut seen = HashSet::new();
    for import in &program.imports {
        let name = import.local_name();
        if build_names.contains(name) && !seen.insert(name) {
            return Err(PhosError::new(
                file,
                import.span,
                format!("Modulname `{name}` mehrfach gebunden."),
            )
            .with_hint("Gib jedem Modul mit `as` einen eigenen Namen."));
        }
    }
    crate::api::validate(program, file)?;
    let build_names = &program.build_modules;
    for test in &mut program.tests {
        eval_stmts(&mut test.body, ctx, file, build_names)?;
    }
    program.imports.retain(|imp| !is_builtin_build_import(imp));
    for re in &program.from_imports {
        if re.path.is_bare() && re.path.segments == ["build"] {
            return Err(PhosError::new(
                file,
                re.span,
                "`from build import ...` wird für das eingebaute Compile-Time-Modul nicht unterstützt.",
            )
            .with_hint("Nutze stattdessen `import build` und `build:PROFILE`, `build:OS`, `build:ARCH`."));
        }
    }

    for item in &mut program.items {
        match item {
            Item::Fn(f) => eval_stmts(&mut f.body, ctx, file, build_names)?,
            Item::Const(c) => {
                subst_expr(&mut c.value, ctx, file, build_names)?;
                program.constants.insert(c.name.clone(), c.value.clone());
            }
            Item::TypeNewtype(t) => {
                if let Some(condition) = &mut t.where_clause {
                    subst_expr(condition, ctx, file, build_names)?;
                }
            }
            Item::TypeAll(t) => {
                for f in &mut t.fields {
                    if let Some(value) = &mut f.default {
                        subst_expr(value, ctx, file, build_names)?;
                    }
                }
                for cond in &mut t.where_clauses {
                    subst_expr(cond, ctx, file, build_names)?;
                }
            }
            _ => {}
        }
    }

    Ok(())
}

fn build_bindings(imports: &[ImportDecl]) -> impl Iterator<Item = String> {
    imports
        .iter()
        .filter(|imp| is_builtin_build_import(imp))
        .map(|imp| imp.local_name().to_owned())
}

fn eval_top_comptime_if(
    cif: TopComptimeIf,
    ctx: &BuildContext,
    file: &str,
    build_names: &mut HashSet<String>,
    imports: &mut Vec<ImportDecl>,
    from_imports: &mut Vec<FromImportDecl>,
    items: &mut Vec<Item>,
) -> Result<(), PhosError> {
    let mut selected: Option<TopBlock> = None;
    for (cond, block) in cif.branches {
        if eval_comptime_cond(&cond, ctx, file, build_names)? {
            selected = Some(block);
            break;
        }
    }
    if selected.is_none() {
        selected = cif.else_body;
    }

    if let Some(block) = selected {
        build_names.extend(build_bindings(&block.imports));
        imports.extend(block.imports);
        from_imports.extend(block.from_imports);
        items.extend(block.items);
        for nested in block.comptime_ifs {
            eval_top_comptime_if(nested, ctx, file, build_names, imports, from_imports, items)?;
        }
    }
    Ok(())
}

fn eval_stmts(
    stmts: &mut Vec<Stmt>,
    ctx: &BuildContext,
    file: &str,
    build_names: &HashSet<String>,
) -> Result<(), PhosError> {
    let original = std::mem::take(stmts);
    for stmt in original {
        match stmt {
            Stmt::ComptimeIf {
                branches,
                else_body,
                ..
            } => {
                let mut selected: Option<Vec<Stmt>> = None;
                for (cond, body) in branches {
                    if eval_comptime_cond(&cond, ctx, file, build_names)? {
                        selected = Some(body);
                        break;
                    }
                }
                if selected.is_none() {
                    selected = else_body;
                }
                if let Some(mut body) = selected {
                    eval_stmts(&mut body, ctx, file, build_names)?;
                    stmts.extend(body);
                }
            }
            mut other => {
                eval_stmt_inner(&mut other, ctx, file, build_names)?;
                stmts.push(other);
            }
        }
    }
    Ok(())
}

fn eval_stmt_inner(
    stmt: &mut Stmt,
    ctx: &BuildContext,
    file: &str,
    build_names: &HashSet<String>,
) -> Result<(), PhosError> {
    match stmt {
        Stmt::Break { .. } | Stmt::Continue { .. } | Stmt::Extern { .. } => Ok(()),
        Stmt::Bind { value, .. } => subst_expr(value, ctx, file, build_names),
        Stmt::Assign { target, value, .. } => {
            subst_expr(target, ctx, file, build_names)?;
            subst_expr(value, ctx, file, build_names)
        }
        Stmt::CompoundAssign { target, value, .. } => {
            subst_expr(target, ctx, file, build_names)?;
            subst_expr(value, ctx, file, build_names)
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                subst_expr(v, ctx, file, build_names)?;
            }
            Ok(())
        }
        Stmt::If {
            branches,
            else_body,
            ..
        } => {
            for (cond, body) in branches {
                subst_expr(cond, ctx, file, build_names)?;
                eval_stmts(body, ctx, file, build_names)?;
            }
            if let Some(eb) = else_body {
                eval_stmts(eb, ctx, file, build_names)?;
            }
            Ok(())
        }
        Stmt::ComptimeIf { .. } => unreachable!("handled in eval_stmts"),
        Stmt::While { cond, body, .. } => {
            subst_expr(cond, ctx, file, build_names)?;
            eval_stmts(body, ctx, file, build_names)
        }
        Stmt::For { iter, body, .. } => {
            subst_expr(iter, ctx, file, build_names)?;
            eval_stmts(body, ctx, file, build_names)
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            if let Some(value) = scrutinee {
                subst_expr(value, ctx, file, build_names)?;
            }
            subst_arms(arms, ctx, file, build_names)
        }
        Stmt::Start { tasks: body, .. }
        | Stmt::Wait { tasks: body, .. }
        | Stmt::With { body, .. } => eval_stmts(body, ctx, file, build_names),
        Stmt::Drop { expr, .. } | Stmt::Expr { expr, .. } => {
            subst_expr(expr, ctx, file, build_names)
        }
    }
}

fn subst_arms(
    arms: &mut [MatchArm],
    ctx: &BuildContext,
    file: &str,
    build_names: &HashSet<String>,
) -> Result<(), PhosError> {
    for arm in arms {
        subst_pattern(&mut arm.pattern, ctx, file, build_names)?;
        match &mut arm.body {
            MatchBody::Expr(e) => subst_expr(e, ctx, file, build_names)?,
            MatchBody::Block(b) => eval_stmts(b, ctx, file, build_names)?,
        }
    }
    Ok(())
}

fn subst_pattern(
    pattern: &mut Pattern,
    ctx: &BuildContext,
    file: &str,
    build_names: &HashSet<String>,
) -> Result<(), PhosError> {
    match pattern {
        Pattern::Condition(c) => subst_expr(c, ctx, file, build_names),
        Pattern::Variant {
            path,
            dotted_prefix,
            bindings,
            span,
        } => {
            if let [module, member] = path.as_slice()
                && dotted_prefix.is_none()
                && bindings.is_empty()
                && build_names.contains(module)
            {
                *pattern =
                    Pattern::Str(resolve_build_const(member, *span, ctx, file, true)?, *span);
            } else {
                for binding in bindings {
                    subst_pattern(binding, ctx, file, build_names)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn subst_expr(
    expr: &mut Expr,
    ctx: &BuildContext,
    file: &str,
    build_names: &HashSet<String>,
) -> Result<(), PhosError> {
    if let Expr::ModuleAccess {
        module,
        member,
        span,
    } = expr
        && build_names.contains(module)
    {
        let val = resolve_build_const(member, *span, ctx, file, true)?;
        *expr = Expr::Str(val, *span);
        return Ok(());
    }

    match expr {
        Expr::Int(_, _)
        | Expr::Float(_, _)
        | Expr::Str(_, _)
        | Expr::Bool(_, _)
        | Expr::Ident(_, _)
        | Expr::ModuleAccess { .. } => Ok(()),
        Expr::Embed(..) | Expr::Quantity { .. } | Expr::UnitNumber(..) => Ok(()),
        Expr::UnitRaw(e, _) | Expr::UnitWrap(_, e, _) | Expr::Convert(e, ..) | Expr::Cast(e, _) => {
            subst_expr(e, ctx, file, build_names)
        }
        Expr::Map(pairs, _) => {
            for (key, val) in pairs {
                subst_expr(key, ctx, file, build_names)?;
                subst_expr(val, ctx, file, build_names)?;
            }
            Ok(())
        }
        Expr::Object { head, body, .. } => {
            subst_expr(head, ctx, file, build_names)?;
            eval_stmts(body, ctx, file, build_names)
        }
        Expr::OrMatch { expr, arms, .. } => {
            subst_expr(expr, ctx, file, build_names)?;
            subst_arms(arms, ctx, file, build_names)
        }
        Expr::Format(items, _) | Expr::List(items, _) => {
            for it in items {
                subst_expr(it, ctx, file, build_names)?;
            }
            Ok(())
        }
        Expr::Field { object, .. } => subst_expr(object, ctx, file, build_names),
        Expr::Call { callee, args, .. } => {
            subst_expr(callee, ctx, file, build_names)?;
            for arg in args {
                subst_expr(&mut arg.value, ctx, file, build_names)?;
            }
            Ok(())
        }
        Expr::Index { object, index, .. } => {
            subst_expr(object, ctx, file, build_names)?;
            subst_expr(index, ctx, file, build_names)
        }
        Expr::Range { start, end, .. } => {
            subst_expr(start, ctx, file, build_names)?;
            subst_expr(end, ctx, file, build_names)
        }
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } | Expr::Attach { expr, .. } => {
            subst_expr(expr, ctx, file, build_names)
        }
        Expr::Binary { left, right, .. } => {
            subst_expr(left, ctx, file, build_names)?;
            subst_expr(right, ctx, file, build_names)
        }
        Expr::OrElse { expr, fallback, .. } => {
            subst_expr(expr, ctx, file, build_names)?;
            subst_expr(fallback, ctx, file, build_names)
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            if let Some(value) = scrutinee {
                subst_expr(value, ctx, file, build_names)?;
            }
            subst_arms(arms, ctx, file, build_names)
        }
        Expr::If {
            branches,
            else_body,
            ..
        } => {
            for (cond, body) in branches {
                subst_expr(cond, ctx, file, build_names)?;
                eval_stmts(body, ctx, file, build_names)?;
            }
            eval_stmts(else_body, ctx, file, build_names)?;
            Ok(())
        }
        Expr::ForeignBlock { inputs, .. } => {
            for inp in inputs {
                subst_expr(inp, ctx, file, build_names)?;
            }
            Ok(())
        }
    }
}

fn resolve_build_const(
    member: &str,
    span: Span,
    ctx: &BuildContext,
    file: &str,
    has_build_import: bool,
) -> Result<String, PhosError> {
    if !has_build_import {
        return Err(PhosError::new(
            file,
            span,
            format!("`build:{member}` verwendet das eingebaute Modul `build`, ohne dass es importiert wurde."),
        )
        .with_hint("Füge `import build` am Anfang der Datei hinzu."));
    }
    match member {
        "profile" | "PROFILE" => Ok(ctx.profile.clone()),
        "OS" => Ok(ctx.os.clone()),
        "ARCH" => Ok(ctx.arch.clone()),
        other => Err(PhosError::new(
            file,
            span,
            format!("Unbekannte Compile-Time-Konstante `build:{other}`."),
        )
        .with_hint(
            "Verfügbar im eingebauten Modul `build`: `build:profile` (auch `build:PROFILE`), `build:OS`, `build:ARCH`.",
        )),
    }
}

fn eval_comptime_cond(
    expr: &Expr,
    ctx: &BuildContext,
    file: &str,
    build_names: &HashSet<String>,
) -> Result<bool, PhosError> {
    match eval_comptime_expr(expr, ctx, file, build_names)? {
        ComptimeVal::Bool(b) => Ok(b),
        ComptimeVal::Str(_) => Err(PhosError::new(
            file,
            expr.span(),
            "Die Bedingung von `comptime if` muss einen Wahrheitswert (`bool`) ergeben, keinen String.",
        )
        .with_hint("Vergleiche z. B. mit `==` oder `!=` (etwa `build:PROFILE == \"dev\"`).")),
    }
}

fn eval_comptime_expr(
    expr: &Expr,
    ctx: &BuildContext,
    file: &str,
    build_names: &HashSet<String>,
) -> Result<ComptimeVal, PhosError> {
    if let Expr::Field {
        object,
        field,
        span,
        ..
    } = expr
        && let Expr::Ident(name, _) = object.as_ref()
        && build_names.contains(name)
    {
        return Err(ModuleDot {
            module: name.clone(),
            member: field.clone(),
            span: *span,
        }
        .error(file));
    }
    match expr {
        Expr::Str(s, _) => Ok(ComptimeVal::Str(s.clone())),
        Expr::Bool(b, _) => Ok(ComptimeVal::Bool(*b)),
        Expr::ModuleAccess {
            module,
            member,
            span,
        } if module == "build" || build_names.contains(module) => {
            let val = resolve_build_const(member, *span, ctx, file, build_names.contains(module))?;
            Ok(ComptimeVal::Str(val))
        }
        Expr::Unary {
            op: UnaryOp::Not,
            expr,
            span,
        } => match eval_comptime_expr(expr, ctx, file, build_names)? {
            ComptimeVal::Bool(b) => Ok(ComptimeVal::Bool(!b)),
            ComptimeVal::Str(_) => Err(PhosError::new(
                file,
                *span,
                "`not` in `comptime if` erwartet einen Wahrheitswert (`bool`).",
            )),
        },
        Expr::Binary {
            op,
            left,
            right,
            span,
        } => match op {
            BinaryOp::And => {
                let l = expect_bool(
                    eval_comptime_expr(left, ctx, file, build_names)?,
                    left.span(),
                    file,
                    "and",
                )?;
                let r = expect_bool(
                    eval_comptime_expr(right, ctx, file, build_names)?,
                    right.span(),
                    file,
                    "and",
                )?;
                Ok(ComptimeVal::Bool(l && r))
            }
            BinaryOp::Or => {
                let l = expect_bool(
                    eval_comptime_expr(left, ctx, file, build_names)?,
                    left.span(),
                    file,
                    "or",
                )?;
                let r = expect_bool(
                    eval_comptime_expr(right, ctx, file, build_names)?,
                    right.span(),
                    file,
                    "or",
                )?;
                Ok(ComptimeVal::Bool(l || r))
            }
            BinaryOp::Eq | BinaryOp::Ne => {
                let l = eval_comptime_expr(left, ctx, file, build_names)?;
                let r = eval_comptime_expr(right, ctx, file, build_names)?;
                let eq = match (l, r) {
                    (ComptimeVal::Str(a), ComptimeVal::Str(b)) => a == b,
                    (ComptimeVal::Bool(a), ComptimeVal::Bool(b)) => a == b,
                    _ => {
                        return Err(PhosError::new(
                            file,
                            *span,
                            "Inkompatible Typen im `comptime if`-Vergleich (String vs. Bool).",
                        ));
                    }
                };
                Ok(ComptimeVal::Bool(if *op == BinaryOp::Eq { eq } else { !eq }))
            }
            _ => Err(PhosError::new(
                file,
                *span,
                "Dieser Operator wird in einer `comptime if`-Bedingung nicht unterstützt.",
            )
            .with_hint(
                "Unterstützt: `==`, `!=`, `and`, `or`, `not`, Klammern, String-/Bool-Literale sowie `build:PROFILE`, `build:OS`, `build:ARCH`.",
            )),
        },
        other => Err(PhosError::new(
            file,
            other.span(),
            "Ausdruck kann nicht zur Compile-Zeit in `comptime if` ausgewertet werden.",
        )
        .with_hint(
            "Unterstützt: `==`, `!=`, `and`, `or`, `not`, Klammern, String-/Bool-Literale sowie `build:PROFILE`, `build:OS`, `build:ARCH`.",
        )),
    }
}

fn expect_bool(val: ComptimeVal, span: Span, file: &str, op_name: &str) -> Result<bool, PhosError> {
    match val {
        ComptimeVal::Bool(b) => Ok(b),
        ComptimeVal::Str(_) => Err(PhosError::new(
            file,
            span,
            format!("`{op_name}` in `comptime if` erwartet Wahrheitswerte (`bool`)."),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;
    use crate::parser::parse;

    fn parse_and_eval(src: &str, ctx: &BuildContext) -> Result<Program, PhosError> {
        let toks = lex(src, "test.phos")?;
        let mut prog = parse(toks, "test.phos")?;
        evaluate_program(&mut prog, ctx, "test.phos")?;
        Ok(prog)
    }

    #[test]
    fn evaluates_boolean_logic_and_parens() {
        let src = r#"import build

comptime if (build:OS == "macos" or build:OS == "linux") and not build:PROFILE == "prod":
    def pick() -> str:
        return "unix-nonprod"
else:
    def pick() -> str:
        return "other"
"#;
        let ctx = BuildContext {
            profile: "staging".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            lto: None,
            size_optimization: None,
        };
        let prog = parse_and_eval(src, &ctx).expect("should evaluate");
        assert!(prog.comptime_ifs.is_empty());
        assert_eq!(prog.items.len(), 1);
        let Item::Fn(f) = &prog.items[0] else {
            panic!("expected fn");
        };
        assert_eq!(f.name, "pick");
        let Stmt::Return {
            value: Some(Expr::Str(s, _)),
            ..
        } = &f.body[0]
        else {
            panic!("expected return str");
        };
        assert_eq!(s, "unix-nonprod");
    }

    #[test]
    fn rejects_unknown_build_const_and_missing_import() {
        let missing_imp = "comptime if build:PROFILE == \"dev\":\n    def f():\n        return\n";
        let err = parse_and_eval(missing_imp, &BuildContext::dev()).unwrap_err();
        assert!(err.message.contains("importiert"), "err: {}", err.message);

        let unknown =
            "import build\ncomptime if build:UNKNOWN == \"x\":\n    def f():\n        return\n";
        let err = parse_and_eval(unknown, &BuildContext::dev()).unwrap_err();
        assert!(
            err.message.contains("build:UNKNOWN"),
            "err: {}",
            err.message
        );
    }
}
