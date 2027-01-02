use super::*;
impl Parser<'_> {
    fn positive_factor(&mut self) -> Result<u128, PhosError> {
        let tok = self.bump();
        if let TokenKind::Int(n) = tok.kind
            && n > 0
        {
            return Ok(n);
        }
        Err(PhosError::new(
            self.file,
            tok.span,
            "Skalierungsfaktor muss eine positive ganze Zahl sein.",
        ))
    }

    pub(super) fn parse_unit(&mut self) -> Result<UnitDecl, PhosError> {
        let span = self.bump().span;
        let name = self.expect_ident("Einheitentyp")?.0;
        self.expect(&TokenKind::Ident("unit".into()), "unit")?;
        let mut factors = vec![];
        let mut sign = 1;
        loop {
            factors.push((self.expect_ident("Zahlentyp oder Dimension")?.0, sign));
            if self.eat(&TokenKind::Slash) {
                sign = -1
            } else if self.eat(&TokenKind::Star) {
                sign = 1
            } else {
                break;
            }
        }
        self.expect(&TokenKind::Colon, ":")?;
        self.expect(&TokenKind::Newline, "Zeilenumbruch")?;
        self.expect(&TokenKind::Indent, "eingerückte Skalen")?;
        self.expect(&TokenKind::Ident("base".into()), "base")?;
        let base = self.expect_ident("Basisskala")?.0;
        let mut scales = vec![];
        loop {
            let (scale, num, den) = if scales.is_empty() {
                (base.clone(), 1, 1)
            } else {
                let (scale, s) = self.expect_ident("Skala")?;
                if scales.iter().any(|v: &Scale| v.name == scale) {
                    return Err(PhosError::new(self.file, s, "Doppelte Skala."));
                }
                self.expect(&TokenKind::ColonEq, ":=")?;
                let num = self.positive_factor()?;
                let den = if self.eat(&TokenKind::Slash) {
                    self.positive_factor()?
                } else {
                    1
                };
                self.expect(&TokenKind::Ident(base.clone()), &base)?;
                (scale, num, den)
            };
            let tok = self.bump();
            let TokenKind::Str(symbol) = tok.kind else {
                return Err(PhosError::new(
                    self.file,
                    tok.span,
                    "Skalensymbol als String erwartet.",
                ));
            };
            scales.push(Scale {
                name: scale,
                symbol,
                num,
                den,
            });
            self.expect(&TokenKind::Newline, "Zeilenumbruch")?;
            self.skip_newlines();
            if self.eat(&TokenKind::Dedent) {
                break;
            }
        }
        Ok(UnitDecl {
            name,
            span,
            factors,
            scales,
            repr: String::new(),
        })
    }

    pub(super) fn number(&mut self, number: String, span: Span) -> Result<Expr, PhosError> {
        if matches!(self.peek().kind, TokenKind::Ident(_)) {
            let (mut first, end) = self.expect_ident("Skala")?;
            if self.check(&TokenKind::Colon) && self.peek_n(2).kind == TokenKind::Dot {
                self.bump();
                first = format!("{first}::{}", self.expect_ident("Einheitentyp")?.0);
            }
            let (unit, scale, end) = if self.eat(&TokenKind::Dot) {
                let (scale, end) = self.expect_ident("Skala")?;
                (Some(first), scale, end)
            } else {
                (None, first, end)
            };
            Ok(Expr::Quantity {
                number,
                unit,
                scale,
                span: span.merge(end),
            })
        } else if number.contains('.') {
            number
                .parse()
                .map(|native| {
                    Expr::Float(
                        crate::ast::FloatLiteral {
                            native,
                            digits: number,
                        },
                        span,
                    )
                })
                .map_err(|_| PhosError::new(self.file, span, "Ungültige Zahl."))
        } else {
            number
                .parse()
                .map(|n| Expr::Int(n, span))
                .map_err(|_| PhosError::new(self.file, span, "Ungültige Ganzzahl."))
        }
    }
}
