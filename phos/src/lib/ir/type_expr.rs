use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeExpr {
    Named {
        path: Vec<String>,
        args: Vec<TypeExpr>,
        span: Span,
    },
    Optional {
        inner: Box<TypeExpr>,
        span: Span,
    },
    FnType {
        params: Vec<TypeExpr>,
        ret: Option<Box<TypeExpr>>,
        span: Span,
    },
}

impl TypeExpr {
    pub(crate) fn is_slice(&self) -> bool {
        matches!(self, Self::Named { path, .. } if path == &["Slice"])
    }

    pub(crate) fn sequence_index_type(self, index: &Expr, span: Span) -> Option<Self> {
        let Self::Named { path, args, .. } = self else {
            return None;
        };
        if matches!(path.as_slice(), [name] if matches!(name.as_str(), "Map" | "map")) {
            return args.into_iter().nth(1);
        }
        if !matches!(path.as_slice(), [name] if matches!(name.as_str(), "List" | "list" | "Slice"))
        {
            return None;
        }
        if matches!(index, Expr::Range { .. }) {
            Some(Self::Named {
                path: vec!["Slice".into()],
                args,
                span,
            })
        } else {
            args.into_iter().next()
        }
    }

    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Named { span, .. }
            | TypeExpr::Optional { span, .. }
            | TypeExpr::FnType { span, .. } => *span,
        }
    }
}
