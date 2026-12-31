//! Explicit local fixed-wide values and isolated validated signatures.
use super::*;
use std::collections::{HashMap, HashSet};

impl Parser<'_> {
    /// Header-only prepass over lexer tokens. All declarations must use
    /// exactly the same ordinary header grammar and each body must have a
    /// balanced indentation envelope. Actual parsing/validation still runs.
    pub(super) fn wide_header_prepass(&mut self) -> Option<HashMap<String, WideSignature>> {
        let mut program = Program::default();
        self.skip_newlines();
        while !self.check(&TokenKind::Eof) {
            if !self.check(&TokenKind::Fn) {
                return None;
            }
            let header = self.parse_fn_header(false).ok()?;
            self.expect(&TokenKind::Newline, "Zeilenumbruch nach `:`")
                .ok()?;
            self.expect(&TokenKind::Indent, "eingerückter Block").ok()?;
            let mut depth = 1usize;
            while depth != 0 {
                match self.peek().kind {
                    TokenKind::Indent => depth += 1,
                    TokenKind::Dedent => depth -= 1,
                    TokenKind::Eof => return None,
                    _ => {}
                }
                // Do not clone literal/foreign body tokens merely to skip them.
                self.pos += 1;
            }
            program.items.push(Item::Fn(header));
            self.skip_newlines();
        }
        wide_signatures(&program, self.file).ok()
    }

    pub(super) fn try_wide_call_literal(
        &mut self,
        kind: WideIntKind,
    ) -> Result<Option<Expr>, PhosError> {
        let negative = self.check(&TokenKind::Minus);
        let offset = usize::from(negative);
        if !matches!(
            self.peek_n(offset).kind,
            TokenKind::Int(_) | TokenKind::WideDecimal(_)
        ) || !matches!(
            self.peek_n(offset + 1).kind,
            TokenKind::Comma | TokenKind::RParen
        ) {
            return Ok(None);
        }
        self.parse_wide_decimal(kind).map(Some)
    }

    pub(super) fn parse_wide_decimal(&mut self, kind: WideIntKind) -> Result<Expr, PhosError> {
        let start = self.peek().span;
        let negative = self.eat(&TokenKind::Minus);
        let token = self.bump();
        let digits = match token.kind {
            TokenKind::Int(value) => value.to_string(),
            TokenKind::WideDecimal(value) => value,
            _ => return Err(self.wide_error(token.span)),
        };
        let span = start.merge(token.span);
        let decimal = kind.literal(&digits, negative).ok_or_else(|| {
            PhosError::new(
                self.file,
                span,
                format!("Ganzzahl außerhalb des {}-Bereichs.", kind.name()),
            )
        })?;
        Ok(Expr::WideInt(kind, decimal, span))
    }

    pub(super) fn parse_wide_binding(&mut self, kind: WideIntKind) -> Result<Stmt, PhosError> {
        if self.wide_locals.is_none() {
            return Err(self.wide_error(self.peek().span));
        }
        let (name, name_span) = self.expect_ident("Variablenname")?;
        let ty = kind.ty(self.bump().span);
        self.expect(
            &TokenKind::ColonEq,
            "`:=` für lokale breite Ganzzahl-Literalbindung",
        )?;
        let start = self.peek().span;
        let negated_identifier = matches!(self.peek().kind, TokenKind::Minus)
            && matches!(self.peek_n(1).kind, TokenKind::Ident(_));
        if matches!(self.peek().kind, TokenKind::Ident(_)) || negated_identifier {
            if matches!(self.peek().kind, TokenKind::Ident(_))
                && matches!(self.peek_n(1).kind, TokenKind::Shl | TokenKind::Shr)
            {
                let offset = if matches!(self.peek_n(2).kind, TokenKind::Minus) {
                    3
                } else {
                    2
                };
                if matches!(self.peek_n(offset).kind, TokenKind::WideDecimal(_))
                    && matches!(
                        self.peek_n(offset + 1).kind,
                        TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof
                    )
                {
                    return Err(self.wide_shift_error(
                        self.peek_n(2).span.merge(self.peek_n(offset).span),
                        kind,
                    ));
                }
            }
            let value = self.parse_stmt_expr()?;
            if let Some((_, _, right)) = value.direct_wide_shift()
                && right.direct_integer_literal()
                && !right
                    .wide_shift_literal_distance()
                    .is_some_and(|count| count < kind.width())
            {
                return Err(self.wide_shift_error(right.span(), kind));
            }
            let supported = if negated_identifier {
                kind.signed() && value.direct_negated_identifier().is_some()
            } else {
                matches!(&value, Expr::Call { callee, .. } if matches!(callee.as_ref(), Expr::Ident(..)))
                    || value.direct_wide_binary().is_some()
                    || value.direct_wide_shift().is_some()
            };
            if !supported {
                return Err(self.wide_error(value.span()));
            }
            *self.wide_locals.as_mut().expect("enabled above") += 1;
            self.eat(&TokenKind::Newline);
            let span = name_span.merge(value.span());
            return Ok(Stmt::Bind {
                name,
                name_span,
                ty: Some(ty),
                value,
                span,
            });
        }
        let negative = self.eat(&TokenKind::Minus);
        let token = self.bump();
        let digits = match token.kind {
            TokenKind::Int(value) => value.to_string(),
            TokenKind::WideDecimal(value) => value,
            _ => return Err(self.wide_error(token.span)),
        };
        if !matches!(
            self.peek().kind,
            TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof
        ) {
            return Err(self.wide_error(self.peek().span));
        }
        let span = start.merge(token.span);
        let decimal = kind.literal(&digits, negative).ok_or_else(|| {
            PhosError::new(
                self.file,
                span,
                format!("Ganzzahl außerhalb des {}-Bereichs.", kind.name()),
            )
        })?;
        *self.wide_locals.as_mut().expect("enabled above") += 1;
        self.eat(&TokenKind::Newline);
        Ok(Stmt::Bind {
            name,
            name_span,
            ty: Some(ty),
            value: Expr::WideInt(kind, decimal, span),
            span: name_span.merge(span),
        })
    }
    fn wide_shift_error(&self, span: Span, kind: WideIntKind) -> PhosError {
        PhosError::new(
            self.file,
            span,
            format!("Ungültiger Shift-Abstand für {}.", kind.name()),
        )
    }

    fn wide_error(&self, span: Span) -> PhosError {
        PhosError::new(
            self.file,
            span,
            "I256/U256 bis I4096/U4096 unterstützen zunächst nur flache lokale Dezimalliteralbindungen, unveränderliche !read-Aliase, direkte Ausgabe und geprüfte Aufrufe in einem eigenständigen Modul.",
        )
    }
    pub(super) fn validate_wide_program(
        &self,
        program: &Program,
        root: bool,
    ) -> Result<(), PhosError> {
        if has_wide_signature(program) {
            if !root {
                return Err(self.wide_error(Span::point(1, 1)));
            }
            return validate_signature_module(program, self.file);
        }
        for condition in &program.comptime_ifs {
            for (_, block) in &condition.branches {
                self.validate_wide_program(block, false)?;
            }
            if let Some(block) = &condition.else_body {
                self.validate_wide_program(block, false)?;
            }
        }
        Ok(())
    }

    pub(super) fn validate_wide_body(
        &self,
        body: &[Stmt],
        expected: usize,
        function_span: Span,
    ) -> Result<(), PhosError> {
        let mut wide = HashMap::new();
        let mut scalar = HashSet::new();
        let mut shift_counts = HashMap::new();
        let mut count = 0;
        for statement in body {
            match statement {
                Stmt::Bind {
                    name,
                    name_span,
                    ty,
                    value: Expr::WideInt(kind, _, _),
                    ..
                } => {
                    if name == "print"
                        || !crate::checker::is_lower_name(name)
                        || scalar.contains(name)
                        || wide.insert(name.clone(), *kind).is_some()
                        || !matches!(ty, Some(TypeExpr::Named {path, args, ..}) if path == &[kind.name()] && args.is_empty())
                    {
                        return Err(self.wide_error(*name_span));
                    }
                    count += 1;
                }
                Stmt::Bind {
                    name,
                    name_span,
                    ty: Some(ty),
                    value,
                    ..
                } if WideIntKind::from_type(ty).is_some()
                    && (value.direct_wide_binary().is_some()
                        || value.direct_negated_identifier().is_some()
                        || value.direct_wide_shift().is_some()) =>
                {
                    let kind = WideIntKind::from_type(ty).expect("checked above");
                    if name == "print"
                        || !crate::checker::is_lower_name(name)
                        || scalar.contains(name)
                        || wide.contains_key(name)
                        || !wide_arithmetic(kind, value, &wide, &shift_counts)
                    {
                        return Err(self.wide_error(*name_span));
                    }
                    wide.insert(name.clone(), kind);
                    count += 1;
                }
                Stmt::Bind {
                    name,
                    name_span,
                    ty: None,
                    value:
                        Expr::Attach {
                            expr,
                            kind: AttachKind::Read,
                            ..
                        },
                    ..
                } if matches!(expr.as_ref(), Expr::Ident(source, _) if wide.contains_key(source)) =>
                {
                    let Expr::Ident(source, _) = expr.as_ref() else {
                        unreachable!("checked above")
                    };
                    let kind = wide[source];
                    if name == "print"
                        || !crate::checker::is_lower_name(name)
                        || scalar.contains(name)
                        || wide.insert(name.clone(), kind).is_some()
                    {
                        return Err(self.wide_error(*name_span));
                    }
                }
                Stmt::Bind {
                    name,
                    name_span,
                    ty,
                    value,
                    ..
                } => {
                    if name == "print" || wide.contains_key(name) || scalar.contains(name)
                        || !(scalar_expr(value, &scalar) || wide_comparison(ty.as_ref(), value, &wide))
                        || !ty.as_ref().is_none_or(|t| matches!(t, TypeExpr::Named {path, args, ..} if path.len() == 1 && args.is_empty() && (crate::types_check::is_builtin_copy_type_name(&path[0]) || path[0] == "Str"))) {
                        return Err(self.wide_error(*name_span));
                    }
                    if let Some(count_type) = ty.as_ref().and_then(TypeExpr::wide_shift_count_type)
                        && value.wide_shift_count_initializer(&|prior| {
                            shift_counts.get(prior) == Some(&count_type)
                        })
                    {
                        shift_counts.insert(name.clone(), count_type);
                    }
                    scalar.insert(name.clone());
                }
                Stmt::Expr {
                    expr: Expr::Call { callee, args, .. },
                    ..
                } if matches!(callee.as_ref(), Expr::Ident(n, _) if n == "print") => {
                    for arg in args {
                        if arg.name.is_some()
                            || !(matches!(&arg.value, Expr::Ident(name, _) if wide.contains_key(name))
                                || matches!(&arg.value, Expr::Attach { expr, kind: AttachKind::Read, .. } if matches!(expr.as_ref(), Expr::Ident(name, _) if wide.contains_key(name)))
                                || scalar_expr(&arg.value, &scalar))
                        {
                            return Err(self.wide_error(arg.span));
                        }
                    }
                }
                _ => return Err(self.wide_error(statement_span(statement))),
            }
        }
        if count != expected {
            return Err(self.wide_error(function_span));
        }
        Ok(())
    }
}
fn statement_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::With { span, .. }
        | Stmt::ComptimeIf { span, .. }
        | Stmt::Extern { span, .. }
        | Stmt::Bind { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::CompoundAssign { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span }
        | Stmt::If { span, .. }
        | Stmt::While { span, .. }
        | Stmt::For { span, .. }
        | Stmt::Match { span, .. }
        | Stmt::Start { span, .. }
        | Stmt::Wait { span, .. }
        | Stmt::Drop { span, .. }
        | Stmt::Expr { span, .. } => *span,
    }
}
fn wide_arithmetic(
    kind: WideIntKind,
    value: &Expr,
    wide: &HashMap<String, WideIntKind>,
    shift_counts: &HashMap<String, &'static str>,
) -> bool {
    if let Some((_, left, right)) = value.direct_wide_shift() {
        return wide.get(left) == Some(&kind)
            && match right {
                Expr::Ident(n, _) => shift_counts.contains_key(n),
                _ => right
                    .wide_shift_literal_distance()
                    .is_some_and(|count| count < kind.width()),
            };
    }
    value.direct_wide_binary().is_some_and(|(_, left, right)| {
        wide.get(left) == Some(&kind) && wide.get(right) == Some(&kind)
    }) || (kind.signed()
        && value
            .direct_negated_identifier()
            .is_some_and(|name| wide.get(name) == Some(&kind)))
}

fn wide_comparison(
    ty: Option<&TypeExpr>,
    value: &Expr,
    wide: &HashMap<String, WideIntKind>,
) -> bool {
    if !matches!(ty, Some(TypeExpr::Named { path, args, .. }) if path == &["Bool"] && args.is_empty())
    {
        return false;
    }
    value.direct_comparison().is_some_and(|(_, left, right)| {
        wide.get(left)
            .is_some_and(|kind| wide.get(right) == Some(kind))
    })
}

fn scalar_expr(expr: &Expr, locals: &HashSet<String>) -> bool {
    match expr {
        Expr::Int(..) | Expr::Float(..) | Expr::Bool(..) | Expr::Str(..) => true,
        Expr::Ident(name, _) => locals.contains(name),
        Expr::Unary { expr, .. } => scalar_expr(expr, locals),
        Expr::Binary { left, right, .. } => scalar_expr(left, locals) && scalar_expr(right, locals),
        _ => false,
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct WideSignature {
    pub(crate) parameters: Vec<WideIntKind>,
    result: Option<WideIntKind>,
}

fn signature_present(f: &FnDecl) -> bool {
    f.params
        .iter()
        .any(|p| p.ty.as_ref().and_then(WideIntKind::from_type).is_some())
        || f.ret
            .as_ref()
            .and_then(|r| WideIntKind::from_type(&r.ty))
            .is_some()
}

pub(crate) fn has_wide_signature(program: &Program) -> bool {
    program
        .items
        .iter()
        .any(|item| matches!(item, Item::Fn(f) if signature_present(f)))
}

fn signature_error(file: &str, span: Span) -> PhosError {
    PhosError::new(
        file,
        span,
        "I256/U256 bis I4096/U4096: breite Signaturen und Aufrufe erfordern ein eigenständiges, flaches Modul mit exakt gleichem breitem Typ, unveränderlichen Parametern, positionalen Argumenten und expliziter lokaler Ergebnisbindung.",
    )
}

/// The initial signature feature deliberately admits only a standalone source
/// module. This makes the complete call graph finite and locally enumerable:
/// every function body, even one containing no wide literal, is validated.
/// The resolved compiler import boundary separately rejects signature modules
/// as dependencies, so a caller cannot escape this validation via an alias.
pub(crate) fn wide_signatures(
    program: &Program,
    file: &str,
) -> Result<HashMap<String, WideSignature>, PhosError> {
    if !has_wide_signature(program) {
        return Ok(HashMap::new());
    }
    let error = |span| signature_error(file, span);
    if !program.imports.is_empty()
        || !program.from_imports.is_empty()
        || !program.contracts.is_empty()
        || program.module_docs.is_some()
        || !program.apis.is_empty()
        || !program.tests.is_empty()
        || !program.comptime_ifs.is_empty()
        || !program.origins.is_empty()
        || !program.build_modules.is_empty()
    {
        return Err(error(Span::point(1, 1)));
    }
    let mut signatures = HashMap::new();
    let mut names = HashSet::new();
    for item in &program.items {
        let Item::Fn(f) = item else {
            return Err(error(Span::point(1, 1)));
        };
        if f.receiver.is_some()
            || f.foreign.is_some()
            || !f.generics.is_empty()
            || !crate::checker::is_lower_name(&f.name)
            || !names.insert(f.name.clone())
            || matches!(f.name.as_str(), "print" | "len")
        {
            return Err(error(f.name_span));
        }
        if !signature_present(f) {
            if !f.params.is_empty() || f.ret.is_some() {
                return Err(error(f.span));
            }
            continue;
        }
        if f.name == "main" || f.params.is_empty() {
            return Err(error(f.span));
        }
        let kinds = f
            .params
            .iter()
            .map(|p| {
                if p.is_self || !matches!(p.attach, None | Some(AttachKind::Read)) {
                    return Err(error(p.span));
                }
                p.ty.as_ref()
                    .and_then(WideIntKind::from_type)
                    .ok_or_else(|| error(p.span))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let kind = kinds[0];
        if kinds.iter().any(|k| *k != kind) {
            return Err(error(f.span));
        }
        let result = if let Some(ret) = &f.ret {
            if ret.attach.is_some() || WideIntKind::from_type(&ret.ty) != Some(kind) {
                return Err(error(ret.span));
            }
            Some(kind)
        } else {
            None
        };
        signatures.insert(
            f.name.clone(),
            WideSignature {
                parameters: kinds,
                result,
            },
        );
    }
    Ok(signatures)
}

pub(crate) fn validate_signature_module(program: &Program, file: &str) -> Result<(), PhosError> {
    let signatures = wide_signatures(program, file)?;
    if signatures.is_empty() {
        return Ok(());
    }
    for item in &program.items {
        let Item::Fn(f) = item else {
            unreachable!("checked above")
        };
        validate_signature_body(f, &signatures, file)?;
    }
    Ok(())
}

fn wide_call(
    value: &Expr,
    signatures: &HashMap<String, WideSignature>,
    wide: &HashMap<String, WideIntKind>,
    file: &str,
) -> Result<Option<WideIntKind>, PhosError> {
    let error = |span| signature_error(file, span);
    let Expr::Call { callee, args, span } = value else {
        return Err(error(value.span()));
    };
    let Expr::Ident(name, _) = callee.as_ref() else {
        return Err(error(*span));
    };
    let signature = signatures.get(name).ok_or_else(|| error(*span))?;
    if args.len() != signature.parameters.len() {
        return Err(error(*span));
    }
    for (arg, expected) in args.iter().zip(&signature.parameters) {
        let valid = match &arg.value {
            Expr::Ident(name, _) => wide.get(name) == Some(expected),
            Expr::WideInt(actual, decimal, _) => {
                let (negative, digits) = decimal
                    .strip_prefix('-')
                    .map_or((false, decimal.as_str()), |s| (true, s));
                actual == expected && expected.literal(digits, negative).as_ref() == Some(decimal)
            }
            _ => false,
        };
        if arg.name.is_some() || !valid {
            return Err(error(arg.span));
        }
    }
    Ok(signature.result)
}

fn validate_signature_body(
    f: &FnDecl,
    signatures: &HashMap<String, WideSignature>,
    file: &str,
) -> Result<(), PhosError> {
    let error = |span| signature_error(file, span);
    let mut wide = HashMap::new();
    let mut scalar = HashSet::new();
    let mut shift_counts = HashMap::new();
    let acceptable_name = |name: &str| {
        name != "print"
            && name != "len"
            && !signatures.contains_key(name)
            && crate::checker::is_lower_name(name)
    };
    let result = signatures.get(&f.name).and_then(|s| s.result);
    if let Some(signature) = signatures.get(&f.name) {
        for (parameter, kind) in f.params.iter().zip(&signature.parameters) {
            if !acceptable_name(&parameter.name)
                || wide.insert(parameter.name.clone(), *kind).is_some()
            {
                return Err(error(parameter.span));
            }
        }
    }
    let mut returned = false;
    for (index, statement) in f.body.iter().enumerate() {
        match statement {
            Stmt::Bind {
                name,
                name_span,
                ty,
                value,
                ..
            } => {
                if name == "print"
                    || name == "len"
                    || signatures.contains_key(name)
                    || wide.contains_key(name)
                    || scalar.contains(name)
                {
                    return Err(error(*name_span));
                }
                if let Some(kind) = ty.as_ref().and_then(WideIntKind::from_type) {
                    if !acceptable_name(name) {
                        return Err(error(*name_span));
                    }
                    match value {
                        Expr::WideInt(actual, decimal, span) => {
                            let (negative, digits) = decimal
                                .strip_prefix('-')
                                .map_or((false, decimal.as_str()), |s| (true, s));
                            if *actual != kind
                                || kind.literal(digits, negative).as_ref() != Some(decimal)
                            {
                                return Err(error(*span));
                            }
                        }
                        Expr::Call { .. }
                            if wide_call(value, signatures, &wide, file)? == Some(kind) => {}
                        _ if wide_arithmetic(kind, value, &wide, &shift_counts) => {}
                        _ => return Err(error(value.span())),
                    }
                    wide.insert(name.clone(), kind);
                } else if ty.is_none()
                    && let Expr::Attach {
                        expr,
                        kind: AttachKind::Read,
                        ..
                    } = value
                    && let Expr::Ident(source, _) = expr.as_ref()
                    && let Some(kind) = wide.get(source).copied()
                {
                    if !acceptable_name(name) {
                        return Err(error(*name_span));
                    }
                    wide.insert(name.clone(), kind);
                } else {
                    if !(scalar_expr(value, &scalar) || wide_comparison(ty.as_ref(), value, &wide))
                        || !ty.as_ref().is_none_or(|t| matches!(t, TypeExpr::Named { path, args, .. } if path.len() == 1 && args.is_empty() && (crate::types_check::is_builtin_copy_type_name(&path[0]) || path[0] == "Str")))
                    { return Err(error(*name_span)); }
                    if let Some(count_type) = ty.as_ref().and_then(TypeExpr::wide_shift_count_type)
                        && value.wide_shift_count_initializer(&|prior| {
                            shift_counts.get(prior) == Some(&count_type)
                        })
                    {
                        shift_counts.insert(name.clone(), count_type);
                    }
                    scalar.insert(name.clone());
                }
            }
            Stmt::Expr {
                expr: Expr::Call { callee, args, .. },
                ..
            } if matches!(callee.as_ref(), Expr::Ident(name, _) if name == "print") => {
                for arg in args {
                    if arg.name.is_some()
                        || !(matches!(&arg.value, Expr::Ident(name, _) if wide.contains_key(name))
                            || matches!(&arg.value, Expr::Attach { expr, kind: AttachKind::Read, .. } if matches!(expr.as_ref(), Expr::Ident(name, _) if wide.contains_key(name)))
                            || scalar_expr(&arg.value, &scalar))
                    {
                        return Err(error(arg.span));
                    }
                }
            }
            Stmt::Expr {
                expr: call @ Expr::Call { .. },
                ..
            } => {
                if wide_call(call, signatures, &wide, file)?.is_some() {
                    return Err(error(call.span()));
                }
            }
            Stmt::Return {
                value: Some(Expr::Ident(name, _)),
                span,
            } if result.is_some() => {
                if wide.get(name).copied() != result || index + 1 != f.body.len() {
                    return Err(error(*span));
                }
                returned = true;
            }
            Stmt::Return {
                value: Some(Expr::WideInt(kind, decimal, span)),
                ..
            } if result.is_some() => {
                let (negative, digits) = decimal
                    .strip_prefix('-')
                    .map_or((false, decimal.as_str()), |s| (true, s));
                if Some(*kind) != result
                    || kind.literal(digits, negative).as_ref() != Some(decimal)
                    || index + 1 != f.body.len()
                {
                    return Err(error(*span));
                }
                returned = true;
            }
            _ => return Err(error(statement_span(statement))),
        }
    }
    if result.is_some() && !returned {
        return Err(error(f.span));
    }
    Ok(())
}
