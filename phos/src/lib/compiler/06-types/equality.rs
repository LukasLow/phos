//! A type can store a function unconditionally or through a type parameter.
//! Keep one witness per source, so even recursion with changing arguments
//! reaches a fixed point without expanding recursive types.
use crate::{ast::*, codegen::ModuleApi, copyability::split_generic_param};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Source {
    Function,
    Parameter(usize),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Summary(BTreeMap<Source, String>);

impl Summary {
    pub fn function_path(&self) -> Option<&str> {
        self.0.get(&Source::Function).map(String::as_str)
    }

    fn include(&mut self, prefix: &str, nested: Self) {
        for (source, path) in nested.0 {
            self.0
                .entry(source)
                .or_insert_with(|| match (prefix, path.as_str()) {
                    ("", _) => path,
                    (_, "") => prefix.to_owned(),
                    _ => format!("{prefix} -> {path}"),
                });
        }
    }
}

impl ModuleApi {
    pub(crate) fn equality_summary(&self, ty: &TypeExpr, generics: &[String]) -> Summary {
        let mut result = Summary::default();
        match ty {
            TypeExpr::FnType { .. } => {
                result.0.insert(Source::Function, "Funktionswert".into());
            }
            TypeExpr::Optional { inner, .. } => {
                result.include("Optional", self.equality_summary(inner, generics));
            }
            TypeExpr::Named { path, args, .. } => {
                let summary = match path.as_slice() {
                    [name] => {
                        if let Some(i) = generics
                            .iter()
                            .position(|g| split_generic_param(g).0 == name)
                        {
                            result.0.insert(Source::Parameter(i), String::new());
                            return result;
                        }
                        self.equality.get(name)
                    }
                    [module, name] => self
                        .dependency(module)
                        .and_then(|api| api.equality.get(name)),
                    _ => None,
                };
                if let Some(summary) = summary {
                    for (&source, prefix) in &summary.0 {
                        match source {
                            Source::Function => {
                                result.0.insert(source, prefix.clone());
                            }
                            Source::Parameter(i) => {
                                if let Some(arg) = args.get(i) {
                                    result.include(prefix, self.equality_summary(arg, generics));
                                }
                            }
                        }
                    }
                } else {
                    // Built-in containers store their arguments directly.
                    for arg in args {
                        result.include(&path.join(":"), self.equality_summary(arg, generics));
                    }
                }
            }
        }
        result
    }

    pub(crate) fn collect_equality(&mut self, program: &Program) {
        let mut definitions = BTreeMap::new();
        for item in &program.items {
            let (name, generics, fields): (&String, &[String], Vec<(String, &TypeExpr)>) =
                match item {
                    Item::TypeAll(s) => (
                        &s.name,
                        &s.generics,
                        s.fields
                            .iter()
                            .map(|f| (format!("{}.{}", s.name, f.name), &f.ty))
                            .collect(),
                    ),
                    Item::TypeOne(e) => {
                        let mut fields = Vec::new();
                        for variant in &e.variants {
                            for (i, f) in variant.fields.iter().enumerate() {
                                let field = if f.name.is_empty() || f.name.starts_with('_') {
                                    format!("[{i}]")
                                } else {
                                    format!(".{}", f.name)
                                };
                                fields.push((format!("{}.{}{field}", e.name, variant.name), &f.ty));
                            }
                        }
                        for error in &e.from_errors {
                            fields.push((format!("{}.from", e.name), &error.ty));
                        }
                        (&e.name, &e.generics, fields)
                    }
                    Item::TypeNewtype(n) => {
                        (&n.name, &[], vec![(format!("{}.value", n.name), &n.base)])
                    }
                    Item::Alias(name, ty) => (name, &[], vec![(name.clone(), ty)]),
                    _ => continue,
                };
            self.equality.insert(name.clone(), Summary::default());
            definitions.insert(name, (generics, fields));
        }
        loop {
            let mut changed = false;
            for (name, (generics, fields)) in &definitions {
                let mut next = Summary::default();
                for (field, ty) in fields {
                    next.include(field, self.equality_summary(ty, generics));
                }
                let current = self.equality.get_mut(*name).unwrap();
                let before = current.0.len();
                current.include("", next);
                changed |= before != current.0.len();
            }
            if !changed {
                break;
            }
        }
    }
}
