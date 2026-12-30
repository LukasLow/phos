//! Build-time expressions share Phos's parser, but have no runtime bindings or I/O.
use crate::{
    ast::{BinaryOp, Expr, Item, UnaryOp},
    lexer::lex,
    parser::{constant_expr, parse},
    templ::{block_end, dedent, ident},
};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Int(i64),
    Bool(bool),
    Text(String),
    Names(Vec<String>),
    Code(String),
    Expression(String),
}
use Value::*;
type Eval = Result<Value, String>;

impl Value {
    fn literal(&self) -> Result<String, String> {
        match self {
            Int(i64::MIN) => Ok("(-9223372036854775807 - 1)".into()),
            Int(n) => Ok(n.to_string()),
            Bool(b) => Ok(b.to_string()),
            Expression(src) => Ok(src.clone()),
            Text(t) => Ok(format!("{t:?}")),
            _ => Err("Erwartet i64, bool oder str als Wertausgabe".into()),
        }
    }
}

fn binary(op: BinaryOp, a: Value, b: Value) -> Eval {
    use BinaryOp::*;
    let n = match (op, a, b) {
        (Add, Int(x), Int(y)) => x.checked_add(y),
        (Sub, Int(x), Int(y)) => x.checked_sub(y),
        (Mul, Int(x), Int(y)) => x.checked_mul(y),
        (Div | Rem, Int(_), Int(0)) => return Err("Division durch null".into()),
        (Div, Int(x), Int(y)) => x.checked_div(y),
        (Rem, Int(x), Int(y)) => x.checked_rem(y),
        (Add, Text(x), Text(y)) => return Ok(Text(x + &y)),
        (Eq, x, y) => return Ok(Bool(x == y)),
        (Ne, x, y) => return Ok(Bool(x != y)),
        (Lt, Int(x), Int(y)) => return Ok(Bool(x < y)),
        (Gt, Int(x), Int(y)) => return Ok(Bool(x > y)),
        (Le, Int(x), Int(y)) => return Ok(Bool(x <= y)),
        (Ge, Int(x), Int(y)) => return Ok(Bool(x >= y)),
        (And, Bool(x), Bool(y)) => return Ok(Bool(x && y)),
        (Or, Bool(x), Bool(y)) => return Ok(Bool(x || y)),
        _ => return Err("Ungültige Operanden im Template".into()),
    };
    n.map(Int).ok_or_else(|| "i64-Überlauf".into())
}

fn definition(body: &str) -> Result<Item, String> {
    let mut lines = body.lines();
    let code = std::iter::once(lines.next().unwrap_or("").to_string())
        .chain(lines.map(str::to_owned))
        .collect::<Vec<_>>()
        .join("\n");
    let tokens = lex(&code, "__body__").map_err(|e| e.message)?;
    let mut p = parse(tokens, "__body__").map_err(|e| e.message)?;
    if p.items.len() != 1 {
        return Err("Erwartet eine dekorierte Definition".into());
    }
    Ok(p.items.remove(0))
}

fn inspect(body: &str, field: &str) -> Eval {
    let mut params = Vec::new();
    let mut fields = Vec::new();
    let name = match definition(body)? {
        Item::Fn(f) => {
            params = f.params.into_iter().map(|p| p.name).collect();
            f.name
        }
        Item::TypeAll(s) => {
            fields = s.fields.into_iter().map(|f| f.name).collect();
            s.name
        }
        Item::TypeOne(e) => {
            fields = e.variants.into_iter().map(|v| v.name).collect();
            e.name
        }
        Item::Const(c) => c.name,
        Item::Unit(u) => u.name,
        Item::Alias(name, _) => name,
        Item::TypeAny(t) => t.name,
        Item::TypeNewtype(t) => t.name,
    };
    match field {
        "name" => Ok(Text(name)),
        "kind" => Ok(Text(body.split_whitespace().next().unwrap().into())),
        "params" => Ok(Names(params)),
        "fields" => Ok(Names(fields)),
        "methods" => Ok(Names(Vec::new())),
        _ => Err(format!("Unbekanntes Definitionsfeld {field}")),
    }
}
fn rename(body: &str, raw: &str) -> Eval {
    let new = match constant_expr(raw.trim()) {
        Ok(Expr::Str(s, _)) => s,
        _ => raw.trim().to_owned(),
    };
    if !ident(&new) {
        return Err("Ungültiger Name für rename".into());
    }
    let Text(old) = inspect(body, "name")? else {
        unreachable!()
    };
    let head = body.lines().next().unwrap();
    let rest = head.split_once(' ').ok_or("Ungültiger Definitionskopf")?.1;
    let pos = head.len() - rest.len() + rest.find(&old).ok_or("Name fehlt im Kopf")?;
    let mut changed = body.to_owned();
    changed.replace_range(pos..pos + old.len(), &new);
    definition(&changed)?;
    Ok(Code(changed))
}

fn registry_key(arg: &crate::ast::CallArg) -> Result<String, String> {
    match &arg.value {
        Expr::Str(key, _) if arg.name.is_none() && !key.trim().is_empty() => Ok(key.clone()),
        _ => Err("Registry-Schlüssel muss ein nichtleeres Stringliteral sein".into()),
    }
}

fn input_arg(input: &str, index: i64) -> Eval {
    let Expr::Call { args, callee, .. } = constant_expr(&format!("args({input})"))? else {
        return Err("Ungültige Argumentliste".into());
    };
    if !matches!(*callee, Expr::Ident(ref n, _) if n == "args")
        || args.iter().any(|a| a.name.is_some())
    {
        return Err("Erwartet Positionsargumente".into());
    }
    let arg = usize::try_from(index)
        .ok()
        .and_then(|i| args.get(i))
        .ok_or_else(|| format!("__input__.arg({index}) außerhalb der Argumentliste"))?;
    match &arg.value {
        Expr::Ident(name, _) => Ok(Expression(name.clone())),
        Expr::Str(s, _) => Ok(Text(s.clone())),
        Expr::Int(i, _) => i64::try_from(*i)
            .map(Int)
            .map_err(|_| "Ganzzahl außerhalb des Template-Bereichs".to_owned()),
        Expr::Bool(b, _) => Ok(Bool(*b)),
        _ => Err("__input__.arg erwartet einen Namen oder ein Literal".into()),
    }
}

struct Context<'a> {
    registry: &'a crate::registry::Registry,
    input: &'a str,
    body: &'a str,
    definition: &'a str,
    locals: HashMap<String, Value>,
    expand: &'a mut dyn FnMut(&str, bool) -> Result<String, String>,
}
impl Context<'_> {
    // Constructors stay Phos expressions. Evaluate their fields with the
    // build interpreter and quote text like any other value output.
    fn entry(&mut self, e: &Expr) -> Result<String, String> {
        if let Expr::Call { callee, args, .. } = e
            && let Expr::Ident(name, _) = callee.as_ref()
        {
            if name == "__collected__" {
                return Err("__collected__ ist nur direkt in __output__ erlaubt".into());
            }
            if args.is_empty() || name == "__register__" {
                return Err("Erwartet Konstruktor mit benannten Feldern".into());
            }
            let mut fields = Vec::new();
            for arg in args {
                let field = arg
                    .name
                    .as_ref()
                    .ok_or("Erwartet benanntes Konstruktorfeld")?;
                fields.push(format!("{field}={}", self.entry(&arg.value)?));
            }
            return Ok(format!("{name}({})", fields.join(", ")));
        }
        self.eval(e, false)?.literal()
    }

    fn eval(&mut self, e: &Expr, constant: bool) -> Eval {
        match e {
            Expr::Int(n, _) => i64::try_from(*n)
                .map(Int)
                .map_err(|_| "Ganzzahl außerhalb des Template-Bereichs".to_owned()),
            Expr::Bool(b, _) => Ok(Bool(*b)),
            Expr::Str(s, _) => Ok(Text(s.clone())),
            Expr::Ident(n, _) if constant => Err(format!(
                "Laufzeitvariable `{n}` ist in .eval() nicht konstant"
            )),
            Expr::Ident(n, _) => match n.as_str() {
                "__body__" => Ok(Text(self.body.into())),
                "__input__" => Ok(Text(self.input.into())),
                _ => self
                    .locals
                    .get(n)
                    .cloned()
                    .ok_or_else(|| format!("Unbekannter Template-Name {n}")),
            },
            Expr::Binary {
                op, left, right, ..
            } => {
                let a = self.eval(left, constant)?;
                if matches!(
                    (op, &a),
                    (BinaryOp::And, Bool(false)) | (BinaryOp::Or, Bool(true))
                ) {
                    return Ok(a);
                }
                binary(*op, a, self.eval(right, constant)?)
            }
            Expr::Unary { op, expr, .. } => match (op, self.eval(expr, constant)?) {
                (UnaryOp::Not, Bool(b)) => Ok(Bool(!b)),
                (UnaryOp::Neg, Int(n)) => n
                    .checked_neg()
                    .map(Int)
                    .ok_or_else(|| "i64-Überlauf".into()),
                _ => Err("Ungültiger unärer Operator".into()),
            },
            Expr::Field { object, field, .. } if !constant => {
                if field == "raw" {
                    return self.eval(object, false);
                }
                if matches!(object.as_ref(),Expr::Ident(n,_) if n=="__body__") {
                    return inspect(self.definition, field);
                }
                match (field.as_str(), self.eval(object, false)?) {
                    ("count", Names(v)) => Ok(Int(v.len() as i64)),
                    _ => Err(format!("Unbekanntes Feld {field}")),
                }
            }
            Expr::Call { callee, args, .. } if !constant => {
                let Expr::Field { object, field, .. } = callee.as_ref() else {
                    return Err("Unbekannter Template-Aufruf".into());
                };
                if field == "arg" && matches!(object.as_ref(),Expr::Ident(n,_) if n=="__input__") {
                    let [arg] = args.as_slice() else {
                        return Err("arg erwartet einen Index".into());
                    };
                    if arg.name.is_some() {
                        return Err("arg erwartet einen Positionsindex".into());
                    }
                    let Int(index) = self.eval(&arg.value, false)? else {
                        return Err("arg erwartet i64".into());
                    };
                    return input_arg(self.input, index);
                }
                let target = self.eval(object, false)?;
                match (field.as_str(), target, args.as_slice()) {
                    ("eval", Text(src), []) => {
                        let code = (self.expand)(&src, false)?;
                        self.eval(&constant_expr(code.trim())?, true)
                    }
                    ("at", Names(list), [arg]) => {
                        let Int(i) = self.eval(&arg.value, false)? else {
                            return Err("Index muss i64 sein".into());
                        };
                        list.get(i as usize)
                            .cloned()
                            .map(Text)
                            .ok_or_else(|| "Index außerhalb der Namensliste".into())
                    }
                    ("rename", Text(_), [arg]) if matches!(object.as_ref(),Expr::Ident(n,_) if n=="__body__") =>
                    {
                        let Text(new) = self.eval(&arg.value, false)? else {
                            return Err("Name muss Text sein".into());
                        };
                        rename(self.definition, &new)
                    }
                    _ => Err(format!("Unzulässiger Template-Aufruf .{field}()")),
                }
            }
            _ => Err("Kein konstanter Template-Ausdruck".into()),
        }
    }
}

enum Statement {
    Bind(String, Expr),
    Register(String, Expr),
}

pub(crate) struct Build {
    statements: Vec<Statement>,
    output: Output,
}
enum Output {
    Code(String),
    Value(Expr),
    Collected(String),
    If(Expr, Box<Build>, Box<Build>),
}
impl Build {
    fn code(&self) -> bool {
        match &self.output {
            Output::Code(_) => true,
            Output::Value(_) | Output::Collected(_) => false,
            Output::If(_, a, _) => a.code(),
        }
    }
    fn execute(&self, ctx: &mut Context<'_>, id: &str) -> Result<String, String> {
        for statement in &self.statements {
            match statement {
                Statement::Bind(name, e) => {
                    let val = ctx.eval(e, false)?;
                    ctx.locals.insert(name.clone(), val);
                }
                Statement::Register(key, e) => {
                    let entry = ctx.entry(e)?;
                    ctx.registry.register(key, entry);
                }
            }
        }
        match &self.output {
            Output::If(test, yes, no) => match ctx.eval(test, false)? {
                Bool(true) => yes.execute(ctx, id),
                Bool(false) => no.execute(ctx, id),
                _ => Err("if erwartet bool".into()),
            },
            Output::Collected(key) => Ok(ctx.registry.list(key)),
            Output::Value(e) => ctx.eval(e, false)?.literal(),
            Output::Code(src) => {
                let mut vars =
                    HashMap::from([("__input__", ctx.input), ("__body__", ctx.definition)]);
                for (k, v) in &ctx.locals {
                    if let Code(body) = v {
                        vars.insert(k.as_str(), body);
                    }
                }
                crate::hygiene::substitute(src, id, &vars, ctx.expand)
            }
        }
    }
}
pub(crate) fn validate(src: &str) -> Result<Build, String> {
    let lines: Vec<_> = src.lines().collect();
    let mut statements = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let line = crate::templ::without_comment(line).trim_end();
        if line.is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let end = block_end(&lines, i + 1, 0);
        let output = if line == "__output__:" {
            let code = dedent(&lines[i + 1..end]);
            if code.is_empty() {
                return Err("Leerer __output__-Block".into());
            }
            Output::Code(code)
        } else if let Some(expr) = line
            .strip_prefix("__output__(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let value = constant_expr(expr.trim())?;
            if let Expr::Call { callee, args, .. } = &value
                && matches!(callee.as_ref(), Expr::Ident(n, _) if n == "__collected__")
            {
                let [key] = args.as_slice() else {
                    return Err("__collected__ erwartet einen Schlüssel".into());
                };
                Output::Collected(registry_key(key)?)
            } else {
                Output::Value(value)
            }
        } else if line.starts_with("__register__(") {
            let Expr::Call { callee, args, .. } = constant_expr(line)? else {
                return Err("Ungültiges __register__".into());
            };
            let [key, value] = args.as_slice() else {
                return Err("__register__ erwartet Schlüssel und Wert".into());
            };
            if !matches!(*callee, Expr::Ident(ref n, _) if n == "__register__")
                || value.name.is_some()
            {
                return Err("Ungültiges __register__".into());
            }
            statements.push(Statement::Register(registry_key(key)?, value.value.clone()));
            continue;
        } else if let Some(test) = line.strip_prefix("if ").and_then(|s| s.strip_suffix(':')) {
            if lines
                .get(end)
                .map(|s| crate::templ::without_comment(s).trim_end())
                != Some("else:")
            {
                return Err("Abschließendes if benötigt else".into());
            }
            let yes = validate(&dedent(&lines[i + 1..end]))?;
            let no = validate(&dedent(&lines[end + 1..]))?;
            if yes.code() != no.code() {
                return Err("Beide Zweige müssen dieselbe Ausgabeform haben".into());
            }
            return Ok(Build {
                statements,
                output: Output::If(constant_expr(test.trim())?, Box::new(yes), Box::new(no)),
            });
        } else if let Some((name, expr)) = line.split_once(":=")
            && ident(name.trim())
        {
            if matches!(
                name.trim(),
                "__input__" | "__body__" | "__output__" | "__register__" | "__collected__"
            ) {
                return Err("Reservierter Name in Template-Bindung".into());
            }
            statements.push(Statement::Bind(
                name.trim().into(),
                constant_expr(expr.trim())?,
            ));
            continue;
        } else {
            return Err(format!("Ungültige Template-Anweisung {line}"));
        };
        let after = if matches!(output, Output::Code(_)) {
            end
        } else {
            i + 1
        };
        if lines[after..]
            .iter()
            .any(|s| !s.trim().is_empty() && !s.trim_start().starts_with('#'))
        {
            return Err("Anweisung nach __output__".into());
        }
        return Ok(Build { statements, output });
    }
    Err("Template ohne __output__".into())
}

pub(crate) fn run(
    build: &Build,
    registry: &crate::registry::Registry,
    input: &str,
    body: &str,
    decorated: Option<&str>,
    id: &str,
    mut expand: impl FnMut(&str, bool) -> Result<String, String>,
) -> Result<String, String> {
    build.execute(
        &mut Context {
            registry,
            input,
            body,
            definition: decorated.unwrap_or(body),
            locals: HashMap::new(),
            expand: &mut expand,
        },
        id,
    )
}
