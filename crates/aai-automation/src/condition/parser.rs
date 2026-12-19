//! The condition parser (recursive descent, depth-limited).

use super::*;

// ---------------------------------------------------------------------------
// Parser (recursive descent, depth-limited)
// ---------------------------------------------------------------------------

pub(super) struct Parser<'a> {
    pub(super) tokens: &'a [(Tok, usize)],
    pub(super) pos: usize,
    pub(super) end: usize,
}

impl Parser<'_> {
    pub(super) fn peek(&self) -> Option<&(Tok, usize)> {
        self.tokens.get(self.pos)
    }

    pub(super) fn at(&self) -> usize {
        self.peek().map_or(self.end, |(_, p)| *p)
    }

    pub(super) fn eat(&mut self, want: &Tok) -> bool {
        if self.peek().is_some_and(|(t, _)| t == want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    pub(super) fn expect(&mut self, want: &Tok) -> Result<(), ConditionError> {
        if self.eat(want) {
            Ok(())
        } else {
            err(format!("expected {}", want.describe()), self.at())
        }
    }

    pub(super) fn or(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        let mut left = self.and(depth)?;
        while self.eat(&Tok::Or) {
            let right = self.and(depth)?;
            left = Expr::Or {
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    pub(super) fn and(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        let mut left = self.unary(depth)?;
        while self.eat(&Tok::And) {
            let right = self.unary(depth)?;
            left = Expr::And {
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    pub(super) fn unary(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        if depth > MAX_DEPTH {
            return err("condition is nested too deeply", self.at());
        }
        if self.eat(&Tok::Not) {
            return Ok(Expr::Not {
                expr: Box::new(self.unary(depth + 1)?),
            });
        }
        self.comparison(depth)
    }

    pub(super) fn comparison(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        let left = self.operand(depth)?;
        if let Some((Tok::Op(op), _)) = self.peek() {
            let op = *op;
            self.pos += 1;
            let right = self.operand(depth)?;
            if let Some((Tok::Op(_), at)) = self.peek() {
                return err(
                    "comparisons cannot be chained; combine them with 'and'",
                    *at,
                );
            }
            return Ok(Expr::Compare {
                op,
                left: Box::new(left),
                right: Box::new(right),
            });
        }
        Ok(left)
    }

    pub(super) fn operand(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        let at = self.at();
        let Some((tok, _)) = self.peek().cloned() else {
            return err("expected a value, a field or '('", at);
        };
        self.pos += 1;
        match tok {
            Tok::Lit(value) => Ok(Expr::Literal { value }),
            Tok::Field(path) => Ok(Expr::Field { path }),
            Tok::LParen => {
                let inner = self.or(depth + 1)?;
                self.expect(&Tok::RParen)?;
                Ok(inner)
            }
            Tok::LBracket => {
                let mut items = Vec::new();
                if !self.eat(&Tok::RBracket) {
                    loop {
                        match self.peek().cloned() {
                            Some((Tok::Lit(v), _)) => {
                                self.pos += 1;
                                items.push(v);
                            }
                            _ => return err("lists may only contain literal values", self.at()),
                        }
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        self.expect(&Tok::Comma)?;
                    }
                }
                Ok(Expr::Literal {
                    value: Value::Array(items),
                })
            }
            Tok::Exists => {
                self.expect(&Tok::LParen)?;
                let path = match self.peek().cloned() {
                    Some((Tok::Field(p), _)) => {
                        self.pos += 1;
                        p
                    }
                    _ => return err("exists(...) takes a field path", self.at()),
                };
                self.expect(&Tok::RParen)?;
                Ok(Expr::Exists { path })
            }
            other => err(format!("unexpected {}", other.describe()), at),
        }
    }
}
