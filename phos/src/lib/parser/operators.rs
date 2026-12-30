use super::*;

impl Parser<'_> {
    pub(super) fn parse_or(&mut self) -> Result<Expr, PhosError> {
        let mut left = self.parse_and()?;
        while self.eat(&TokenKind::Or) {
            let right = self.parse_and()?;
            let span = left.span().merge(right.span());
            left = Expr::Binary {
                op: BinaryOp::Or,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    pub(super) fn parse_and(&mut self) -> Result<Expr, PhosError> {
        let mut left = self.parse_not()?;
        while self.eat(&TokenKind::And) {
            let right = self.parse_not()?;
            let span = left.span().merge(right.span());
            left = Expr::Binary {
                op: BinaryOp::And,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    pub(super) fn parse_not(&mut self) -> Result<Expr, PhosError> {
        if self.check(&TokenKind::Not) {
            let start = self.bump().span;
            let expr = self.parse_not()?;
            let span = start.merge(expr.span());
            return Ok(Expr::Unary {
                op: UnaryOp::Not,
                expr: Box::new(expr),
                span,
            });
        }
        self.parse_comparison()
    }
    pub(super) fn parse_comparison(&mut self) -> Result<Expr, PhosError> {
        let mut left = self.parse_range()?;
        loop {
            let op = if self.check(&TokenKind::Not) && self.peek_n(1).kind == TokenKind::In {
                self.bump();
                self.bump();
                BinaryOp::NotIn
            } else {
                let op = match &self.peek().kind {
                    TokenKind::EqEq => BinaryOp::Eq,
                    TokenKind::NotEq => BinaryOp::Ne,
                    TokenKind::Lt => BinaryOp::Lt,
                    TokenKind::LtEq => BinaryOp::Le,
                    TokenKind::Gt => BinaryOp::Gt,
                    TokenKind::GtEq => BinaryOp::Ge,
                    TokenKind::In => BinaryOp::In,
                    _ => break,
                };
                self.bump();
                op
            };
            let right = self.parse_range()?;
            let span = left.span().merge(right.span());
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    pub(super) fn parse_range(&mut self) -> Result<Expr, PhosError> {
        let left = self.parse_bits(1)?;
        if self.eat(&TokenKind::DotDotEq) {
            let right = self.parse_bits(1)?;
            let span = left.span().merge(right.span());
            return Ok(Expr::Range {
                start: Box::new(left),
                end: Box::new(right),
                inclusive: true,
                span,
            });
        }
        if self.eat(&TokenKind::DotDot) {
            let right = self.parse_bits(1)?;
            let span = left.span().merge(right.span());
            return Ok(Expr::Range {
                start: Box::new(left),
                end: Box::new(right),
                inclusive: false,
                span,
            });
        }
        Ok(left)
    }

    pub(super) fn parse_bits(&mut self, min: u8) -> Result<Expr, PhosError> {
        let mut left = self.parse_additive()?;
        loop {
            let (prec, op) = match self.peek().kind {
                TokenKind::BitOr => (1, BinaryOp::BitOr),
                TokenKind::BitXor => (2, BinaryOp::BitXor),
                TokenKind::BitAnd => (3, BinaryOp::BitAnd),
                TokenKind::Shl => (4, BinaryOp::Shl),
                TokenKind::Shr => (4, BinaryOp::Shr),
                _ => break,
            };
            if prec < min {
                break;
            }
            self.bump();
            let right = self.parse_bits(prec + 1)?;
            let span = left.span().merge(right.span());
            left = Expr::Binary {
                left: Box::new(left),
                right: Box::new(right),
                op,
                span,
            };
        }
        Ok(left)
    }
    pub(super) fn parse_additive(&mut self) -> Result<Expr, PhosError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match &self.peek().kind {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.bump();
            let right = self.parse_multiplicative()?;
            let span = left.span().merge(right.span());
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    pub(super) fn parse_multiplicative(&mut self) -> Result<Expr, PhosError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match &self.peek().kind {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::FloorDiv => BinaryOp::FloorDiv,
                TokenKind::Slash => BinaryOp::Div,

                TokenKind::Percent => BinaryOp::Rem,
                _ => break,
            };
            self.bump();
            let right = self.parse_unary()?;
            let span = left.span().merge(right.span());
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    pub(super) fn parse_unary(&mut self) -> Result<Expr, PhosError> {
        if self.check(&TokenKind::Minus) {
            let start = self.bump().span;
            let expr = self.parse_unary()?;
            let span = start.merge(expr.span());
            return Ok(Expr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(expr),
                span,
            });
        }
        self.parse_postfix()
    }
}
