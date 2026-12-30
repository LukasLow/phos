//! Type information and definite assignment for object construction.
use crate::ast::*;
use crate::span::{PhosError, Span};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub fields: Vec<FieldDecl>,
    pub methods: HashMap<String, Vec<Param>>,
}

#[derive(Clone, Debug)]
pub struct Extension {
    pub module: String,
    pub receiver: String,
    pub method: String,
    pub params: Vec<Param>,
}

impl Extension {
    pub fn trait_name(&self) -> String {
        format!("__Phos_{}_{}", self.receiver, self.method)
    }
}

pub(crate) enum Member<'a> {
    Field(&'a FieldDecl),
    Method(&'a [Param]),
}

impl Shape {
    pub(crate) fn resolve(
        &self,
        name: &str,
        block: bool,
        argc: usize,
        file: &str,
        span: Span,
    ) -> Result<Member<'_>, PhosError> {
        let method = self.methods.get(name);
        if block && let Some(field) = self.field(name) {
            if method.is_some() {
                return Err(PhosError::new(
                    file,
                    span,
                    format!("Mehrdeutiger Block `{name}` (Feld und Methode)."),
                ));
            }
            return Ok(Member::Field(field));
        }
        let Some(params) = method else {
            return Err(PhosError::new(
                file,
                span,
                format!("Unbekannte Methode `{name}`."),
            ));
        };
        let Some((receiver, params)) = params.split_first() else {
            return Err(PhosError::new(file, span, "Methode benötigt self."));
        };
        if !receiver.is_self
            || receiver.attach == Some(AttachKind::Take)
            || params.iter().any(|p| p.is_self)
        {
            return Err(PhosError::new(
                file,
                span,
                "Objektmethoden benötigen self oder self!mut als ersten Parameter.",
            ));
        }
        if params.len() != argc + usize::from(block) {
            return Err(PhosError::new(
                file,
                span,
                format!("Falsche Argumentzahl für `{name}`."),
            ));
        }
        Ok(Member::Method(params))
    }

    pub fn field(&self, name: &str) -> Option<&FieldDecl> {
        self.fields.iter().find(|f| f.name == name)
    }
}

impl FieldDecl {
    pub fn required(&self) -> bool {
        self.default.is_none() && !matches!(self.ty, TypeExpr::Optional { .. })
    }
}

/// A later write conflicts with *any* incoming write. A method or the end of
/// construction requires a write on *every* incoming path.
#[derive(Clone, Default)]
pub(crate) struct Initialization {
    possible: HashSet<String>,
    definite: HashSet<String>,
}

impl Initialization {
    pub fn argument<'a>(
        &mut self,
        shape: &'a Shape,
        arg: &CallArg,
        index: usize,
        file: &str,
    ) -> Result<&'a FieldDecl, PhosError> {
        let name = arg
            .name
            .as_ref()
            .or_else(|| shape.fields.get(index).map(|f| &f.name))
            .ok_or_else(|| PhosError::new(file, arg.span, "Zu viele Konstruktorargumente."))?;
        self.assign(shape, name, file, arg.span)?;
        Ok(shape.field(name).unwrap())
    }

    pub fn assign(
        &mut self,
        shape: &Shape,
        name: &str,
        file: &str,
        span: Span,
    ) -> Result<(), PhosError> {
        if shape.field(name).is_none() {
            return Err(PhosError::new(
                file,
                span,
                format!("Unbekanntes Feld `{name}`."),
            ));
        }
        if !self.possible.insert(name.into()) {
            return Err(PhosError::new(
                file,
                span,
                format!("Feld `{name}` doppelt gesetzt."),
            ));
        }
        self.definite.insert(name.into());
        Ok(())
    }

    pub fn complete(&self, shape: &Shape, file: &str, span: Span) -> Result<(), PhosError> {
        if let Some(f) = shape
            .fields
            .iter()
            .find(|f| f.required() && !self.definite.contains(&f.name))
        {
            return Err(PhosError::new(
                file,
                span,
                format!(
                    "Pflichtfeld `{}` ist nicht auf allen Pfaden initialisiert.",
                    f.name
                ),
            ));
        }
        Ok(())
    }

    pub fn contains(&self, field: &str) -> bool {
        self.definite.contains(field)
    }

    pub fn merge(&mut self, other: Self) {
        self.possible.extend(other.possible);
        self.definite.retain(|name| other.definite.contains(name));
    }
}

pub(crate) fn mutable_name(name: &str) -> bool {
    name.trim_start_matches('_').starts_with(char::is_lowercase)
}

pub(crate) fn check_with(
    name: &str,
    read_only: bool,
    file: &str,
    span: Span,
) -> Result<(), PhosError> {
    if !mutable_name(name) || read_only {
        return Err(PhosError::new(
            file,
            span,
            format!(
                "`{name}!with` benötigt eine veränderbare Variable. Konstanten und !read sind schreibgeschützt."
            ),
        ));
    }
    Ok(())
}

pub(crate) fn register_extension(
    shapes: &mut HashMap<String, Shape>,
    ext: &Extension,
    file: &str,
    span: Span,
    error: &mut Option<PhosError>,
) {
    let path = format!("{}::{}", ext.module, ext.receiver);
    if let Some(shape) = shapes.get_mut(&path)
        && shape
            .methods
            .insert(ext.method.clone(), ext.params.clone())
            .is_some()
    {
        error.get_or_insert_with(|| {
            PhosError::new(
                file,
                span,
                format!("Mehrdeutige Methode `{}.{}`.", ext.receiver, ext.method),
            )
        });
    }
}

/// Object assignments initialize fields. Only their values and branch conditions
/// refer to the enclosing lexical scope.
pub(crate) fn visit_entries(
    entries: &[Stmt],
    visit: &mut impl FnMut(&Expr) -> Result<(), PhosError>,
) -> Result<(), PhosError> {
    for entry in entries {
        match entry {
            Stmt::Assign { value, .. } | Stmt::Expr { expr: value, .. } => visit(value)?,
            Stmt::If {
                branches,
                else_body,
                ..
            }
            | Stmt::ComptimeIf {
                branches,
                else_body,
                ..
            } => {
                for (condition, body) in branches {
                    visit(condition)?;
                    visit_entries(body, visit)?;
                }
                if let Some(body) = else_body {
                    visit_entries(body, visit)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}
