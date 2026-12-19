use crate::{
    Span,
    ast::*,
    diagnostic::Result,
    lexer::{Kind as TokenKind, Kind::*, Token, lex},
};

pub fn parse(source: &str) -> Result<Module> {
    let tokens = lex(source)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
    };
    let mut functions = vec![];
    let mut script = vec![];
    while parser.peek() != Eof {
        if parser.eat(Word("fn")).is_some() {
            functions.push(parser.function()?);
        } else {
            script.push(parser.line()?);
        }
    }
    Ok(Module { functions, script })
}

struct Parser<'s> {
    tokens: &'s [Token<'s>],
    pos: usize,
}

impl<'s> Parser<'s> {
    fn current(&self) -> Token<'s> {
        self.tokens[self.pos]
    }

    fn peek(&self) -> TokenKind<'s> {
        self.current().kind
    }

    fn ahead(&self, n: usize) -> TokenKind<'s> {
        self.tokens.get(self.pos + n).map_or(Eof, |t| t.kind)
    }

    fn eat(&mut self, kind: TokenKind) -> Option<Span> {
        let token = self.current();
        if token.kind != kind {
            return None;
        }
        self.pos += 1;
        Some(token.span)
    }

    fn expect(&mut self, kind: TokenKind) -> Result<Span> {
        self.eat(kind).ok_or_else(|| {
            self.current()
                .span
                .error(format!("expected {kind}, found {}", self.peek()))
        })
    }

    fn name(&mut self) -> Result<Name> {
        let Token { kind, span } = self.current();
        let Word(word) = kind else {
            return Err(span.error(format!("expected a name, found {kind}")));
        };
        if matches!(
            word,
            "fn" | "mut"
                | "if"
                | "else"
                | "while"
                | "for"
                | "loop"
                | "break"
                | "continue"
                | "in"
                | "Array"
                | "match"
                | "do"
                | "try"
                | "uses"
                | "fails"
                | "fail"
                | "true"
                | "false"
                | "Int"
                | "Bool"
                | "Unit"
                | "Ok"
                | "Err"
                | "Console"
                | "Overflow"
                | "_"
        ) {
            return Err(span.error(format!("'{word}' is reserved")));
        }
        self.pos += 1;
        Ok(Name {
            text: word.into(),
            span,
        })
    }

    fn ty(&mut self) -> Result<Type> {
        if self.eat(Word("Array")).is_some() {
            self.expect(Symbol("["))?;
            self.expect(Word("Int"))?;
            self.expect(Symbol("]"))?;
            return Ok(Type::ArrayInt);
        }
        let ty = match self.peek() {
            Word("Int") => Type::Int,
            Word("Bool") => Type::Bool,
            Word("Unit") => Type::Unit,
            other => {
                return Err(self.current().span.error(format!(
                    "expected Int, Bool, Unit or Array[Int], found {other}"
                )));
            }
        };
        self.pos += 1;
        Ok(ty)
    }

    fn function(&mut self) -> Result<Function> {
        let name = self.name()?;
        self.expect(Symbol("("))?;
        let mut params = vec![];
        if self.peek() != Symbol(")") {
            loop {
                let mutable = self.eat(Word("mut")).is_some();
                let param = self.name()?;
                self.expect(Symbol(":"))?;
                params.push(Parameter {
                    name: param,
                    mutable,
                    ty: self.ty()?,
                });
                if self.eat(Symbol(",")).is_none() {
                    break;
                }
            }
        }
        self.expect(Symbol(")"))?;
        let result = if self.eat(Symbol("->")).is_some() {
            self.ty()?
        } else {
            Type::Unit
        };
        self.expect(Newline)?;
        self.expect(Indent)?;
        let fails = self.eat(Word("fails")).is_some();
        if fails {
            self.expect(Word("Overflow"))?;
            self.expect(Newline)?;
        }
        let console = self.eat(Word("uses")).is_some();
        if console {
            self.expect(Word("Console"))?;
            self.expect(Newline)?;
        }
        let body = self.block()?;
        Ok(Function {
            name,
            params,
            result,
            fails,
            console,
            body,
        })
    }

    fn suite(&mut self) -> Result<Block> {
        self.expect(Newline)?;
        self.expect(Indent)?;
        self.block()
    }

    fn block(&mut self) -> Result<Block> {
        let mut body = vec![];
        while self.peek() != Dedent {
            body.push(self.line()?);
        }
        if body.is_empty() {
            return Err(self.current().span.error("expected a block body"));
        }
        self.expect(Dedent)?;
        Ok(body)
    }

    fn line(&mut self) -> Result<Expr> {
        let span = self.current().span;
        if self.eat(Word("break")).is_some() {
            let value = if self.peek() == Newline {
                None
            } else {
                Some(Box::new(self.expr(0, 0)?))
            };
            self.expect(Newline)?;
            return Ok(Expr {
                span,
                kind: Kind::Break(value),
            });
        }
        if self.eat(Word("continue")).is_some() {
            self.expect(Newline)?;
            return Ok(Expr {
                span,
                kind: Kind::Continue,
            });
        }
        if self.eat(Word("fail")).is_some() {
            self.expect(Word("Overflow"))?;
            self.expect(Newline)?;
            return Ok(Expr {
                span,
                kind: Kind::Fail,
            });
        }
        let mutable = self.eat(Word("mut")).is_some();
        if !mutable && self.peek() == Word("try") && self.ahead(2) == Symbol("-=") {
            // Evaluate the checked subtraction before writing the existing binding.
            self.pos += 1;
            let name = self.name()?;
            let op = self.expect(Symbol("-="))?;
            let left = Box::new(Expr {
                span: name.span,
                kind: Kind::Name(name.clone()),
            });
            let right = Box::new(self.expr(0, 0)?);
            self.expect(Newline)?;
            let sub = Expr {
                span: op,
                kind: Kind::Binary {
                    op: Op::Sub,
                    left,
                    right,
                },
            };
            let value = Box::new(Expr {
                span,
                kind: Kind::Try(Box::new(sub)),
            });
            return Ok(Expr {
                span: name.span,
                kind: Kind::Assign {
                    mutable,
                    name,
                    value,
                },
            });
        }
        if mutable || matches!((self.peek(), self.ahead(1)), (Word(_), Symbol("=" | "-="))) {
            let name = self.name()?;
            if self.peek() == Symbol("-=") {
                return Err(self
                    .current()
                    .span
                    .error("checked subtraction requires 'try name -= value'"));
            }
            self.expect(Symbol("="))?;
            let value = Box::new(self.value()?);
            return Ok(Expr {
                span,
                kind: Kind::Assign {
                    mutable,
                    name,
                    value,
                },
            });
        }
        self.value()
    }

    // A block expression consumes its own final newline and dedent.
    fn value(&mut self) -> Result<Expr> {
        if matches!(self.peek(), Word("loop" | "while" | "for")) {
            let span = self.current().span;
            let control = if self.eat(Word("loop")).is_some() {
                Loop::Forever
            } else if self.eat(Word("while")).is_some() {
                Loop::While(Box::new(self.expr(0, 0)?))
            } else {
                self.expect(Word("for"))?;
                let name = self.name()?;
                self.expect(Word("in"))?;
                Loop::For(name, Box::new(self.expr(0, 0)?))
            };
            let body = self.suite()?;
            let otherwise = if let Some(at) = self.eat(Word("else")) {
                if matches!(control, Loop::Forever) {
                    return Err(at.issue(crate::Code::CONTROL, "loop has no natural exit for else"));
                }
                self.suite()?
            } else {
                vec![]
            };
            return Ok(Expr {
                span,
                kind: Kind::Loop {
                    control,
                    body,
                    otherwise,
                },
            });
        }
        if let Some(span) = self.eat(Word("if")) {
            let condition = Box::new(self.expr(0, 0)?);
            let then = self.suite()?;
            let otherwise = if self.eat(Word("else")).is_some() {
                self.suite()?
            } else {
                vec![]
            };
            return Ok(Expr {
                span,
                kind: Kind::If {
                    condition,
                    then,
                    otherwise,
                },
            });
        }
        if let Some(span) = self.eat(Word("match")) {
            return self.match_expr(span);
        }
        let value = self.expr(0, 0)?;
        self.expect(Newline)?;
        Ok(value)
    }

    fn match_expr(&mut self, span: Span) -> Result<Expr> {
        let value = Box::new(self.expr(0, 0)?);
        self.expect(Newline)?;
        self.expect(Indent)?;
        let (mut ok, mut err) = (None, None);
        let mut binding = None;
        while self.peek() != Dedent {
            let arm = self.current();
            let target = match arm.kind {
                Word("Ok") => &mut ok,
                Word("Err") => &mut err,
                _ => return Err(arm.span.error("expected Ok(name) or Err(_)")),
            };
            if let Some((original, _)) = target {
                return Err(arm
                    .span
                    .error(format!("duplicate {} arm", arm.kind))
                    .note(*original, "first arm here"));
            }
            self.pos += 1;
            self.expect(Symbol("("))?;
            if arm.kind == Word("Ok") {
                if self.eat(Word("_")).is_none() {
                    binding = Some(self.name()?);
                }
            } else {
                self.expect(Word("_"))?;
            }
            self.expect(Symbol(")"))?;
            self.expect(Symbol("->"))?;
            *target = Some((
                arm.span,
                if self.peek() == Newline {
                    self.suite()?
                } else {
                    vec![self.line()?]
                },
            ));
        }
        self.expect(Dedent)?;
        let (_, ok) = ok.ok_or_else(|| {
            span.issue(
                crate::Code::EXHAUSTIVE,
                "non-exhaustive match: missing Ok arm",
            )
        })?;
        let (_, err) = err.ok_or_else(|| {
            span.issue(
                crate::Code::EXHAUSTIVE,
                "non-exhaustive match: missing Err arm",
            )
        })?;
        Ok(Expr {
            span,
            kind: Kind::Match {
                value,
                binding,
                ok,
                err,
            },
        })
    }

    fn expr(&mut self, minimum: u8, depth: usize) -> Result<Expr> {
        if depth >= 64 {
            return Err(self
                .current()
                .span
                .error("expression nesting limit exceeded"));
        }
        let mut left = self.prefix(depth + 1)?;
        loop {
            let (op, precedence) = match self.peek() {
                Symbol("==") => (Op::Equal, 1),
                Symbol("<") => (Op::Less, 2),
                Symbol(">") => (Op::Greater, 2),
                Symbol("+") => (Op::Add, 3),
                Symbol("-") => (Op::Sub, 3),
                Symbol("*") => (Op::Mul, 4),
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            let span = self.current().span;
            self.pos += 1;
            let right = self.expr(precedence + 1, depth + 1)?;
            left = Expr {
                span,
                kind: Kind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            };
        }
        Ok(left)
    }

    fn prefix(&mut self, depth: usize) -> Result<Expr> {
        let Token { kind, span } = self.current();
        let kind = match kind {
            Word("try") => {
                self.pos += 1;
                Kind::Try(Box::new(self.expr(5, depth)?))
            }
            Word("true" | "false") => {
                self.pos += 1;
                Kind::Bool(kind == Word("true"))
            }
            Word("Int") => {
                self.pos += 1;
                self.expect(Symbol("."))?;
                let n = match self.peek() {
                    Word("min") => i64::MIN,
                    Word("max") => i64::MAX,
                    _ => return Err(self.current().span.error("expected Int.min or Int.max")),
                };
                self.pos += 1;
                Kind::Int(n)
            }
            Symbol("[") => {
                self.pos += 1;
                let mut values = Vec::new();
                if self.peek() != Symbol("]") {
                    loop {
                        let item = self.expr(0, depth)?;
                        let Kind::Int(n) = item.kind else {
                            return Err(item
                                .span
                                .issue(crate::Code::TYPE, "Array[Int] requires integer literals"));
                        };
                        values.push(n);
                        if self.eat(Symbol(",")).is_none() {
                            break;
                        }
                    }
                }
                self.expect(Symbol("]"))?;
                Kind::Array(values)
            }
            Number(_) => return self.number(None),
            Symbol("-") => {
                self.pos += 1;
                if matches!(self.peek(), Number(_)) {
                    return self.number(Some(span));
                }
                let right = Box::new(self.expr(5, depth)?);
                let left = Box::new(Expr {
                    span,
                    kind: Kind::Int(0),
                });
                Kind::Binary {
                    op: Op::Sub,
                    left,
                    right,
                }
            }
            Symbol("(") => {
                self.pos += 1;
                if self.eat(Symbol(")")).is_some() {
                    Kind::Unit
                } else {
                    let inner = self.expr(0, depth)?;
                    self.expect(Symbol(")"))?;
                    return Ok(inner);
                }
            }
            Word(_) => {
                let marker = self.eat(Word("do"));
                let name = self.name()?;
                if marker.is_none() && self.peek() != Symbol("(") {
                    Kind::Name(name)
                } else {
                    self.expect(Symbol("("))?;
                    let mut args = vec![];
                    if self.peek() != Symbol(")") {
                        loop {
                            args.push(Argument {
                                marker: self.eat(Word("mut")),
                                value: self.expr(0, depth)?,
                            });
                            if self.eat(Symbol(",")).is_none() {
                                break;
                            }
                        }
                    }
                    self.expect(Symbol(")"))?;
                    Kind::Call { marker, name, args }
                }
            }
            _ => return Err(span.error(format!("expected an expression, found {kind}"))),
        };
        Ok(Expr { span, kind })
    }

    fn number(&mut self, sign: Option<Span>) -> Result<Expr> {
        let Token {
            kind: Number(text),
            span,
        } = self.current()
        else {
            unreachable!()
        };
        self.pos += 1;
        let (span, parsed) = match sign {
            Some(minus) => (minus.through(span), format!("-{text}").parse::<i64>()),
            None => (span, text.parse::<i64>()),
        };
        let value = parsed.map_err(|_| {
            span.issue(
                crate::Code::LITERAL,
                "literal outside the signed 64-bit Int range",
            )
        })?;
        Ok(Expr {
            span,
            kind: Kind::Int(value),
        })
    }
}
