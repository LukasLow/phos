use super::*;

impl Parser<'_> {
    pub(super) fn parse_top_const(&mut self) -> Result<ConstDecl, PhosError> {
        let saved = self.pos;
        let (name, name_span) = self.expect_ident("Konstantenname")?;

        // Check `NAME := expr`
        if self.eat(&TokenKind::ColonEq) {
            let value = self.parse_expr()?;
            let end = value.span();
            let _ = self.eat(&TokenKind::Newline);
            return Ok(ConstDecl {
                name,
                name_span,
                ty: None,
                value,
                span: name_span.merge(end),
            });
        }

        // Check `name = expr` (mutable global rejected immediately)
        if self.check(&TokenKind::Eq) {
            return Err(PhosError::new(
                self.file,
                name_span,
                format!("Veränderbare Variable `{name}` auf Modulebene ist nicht erlaubt."),
            )
            .with_hint("Auf Modulebene sind nur feste `GROSS`-Konstanten mit `:=` erlaubt (z. B. `PORT := 8080`)."));
        }

        // Check `NAME Type := expr` or `name Type = expr`
        if matches!(self.peek().kind, TokenKind::Ident(_))
            && let Ok(ty) = self.parse_type()
        {
            if self.eat(&TokenKind::ColonEq) {
                let value = self.parse_expr()?;
                let end = value.span();
                let _ = self.eat(&TokenKind::Newline);
                return Ok(ConstDecl {
                    name,
                    name_span,
                    ty: Some(ty),
                    value,
                    span: name_span.merge(end),
                });
            }
            if self.check(&TokenKind::Eq) {
                return Err(PhosError::new(
                    self.file,
                    name_span,
                    format!("Veränderbare Variable `{name}` auf Modulebene ist nicht erlaubt."),
                )
                .with_hint("Auf Modulebene sind nur feste `GROSS`-Konstanten mit `:=` erlaubt (z. B. `PORT int := 8080`)."));
            }
        }

        self.pos = saved;
        Err(PhosError::new(
            self.file,
            name_span,
            "Laufzeit-Aufrufe oder Anweisungen auf Modulebene sind nicht erlaubt.",
        )
        .with_hint("Packe ausführbaren Code in `def main():` — auf Modulebene sind nur `import`, Typen, Funktionen und feste `GROSS`-Konstanten (`NAME := wert`) erlaubt."))
    }
}
