use crate::{
    Span,
    ast::*,
    diagnostic::Result,
    lexer::{Kind as TokenKind, Kind::*, Token, lex_for_parser},
};

const CONTRACT_ORDER: [&str; 3] = ["fails", "uses", "forbids"];

fn clause_error(span: Span, clause: &str, reason: &str, message: String) -> crate::Diagnostic {
    span.error(message).with(serde_json::json!({
        "contractClause": clause,
        "contractViolation": reason,
        "contractOrder": CONTRACT_ORDER,
    }))
}

// The CLI inventory and parser must agree, including reserved built-ins.
macro_rules! reserved_words {
    ($($word:literal),+ $(,)?) => {
        pub(crate) const RESERVED_WORDS: &[&str] = &[$($word),+];

        pub(crate) fn reserved(word: &str) -> bool {
            matches!(word, $($word)|+)
        }
    };
}

reserved_words! {
    "fn", "mut", "pub", "pkg", "use", "let", "const",
    "discard", "take", "type", "extend", "interface", "Self", "within",
    "as", "if", "else", "while", "for", "loop", "break",
    "continue", "in", "Array", "Buffer", "View", "Result", "Map",
    "Byte", "Option", "Some", "None", "match", "do", "try",
    "effects", "errors", "restrictions", "forbids", "alias", "derive", "where",
    "Invalid", "uses", "fails", "fail", "and", "or", "true",
    "false", "Int", "Float", "Decimal", "HalfEven", "String", "Bool",
    "Unit", "Ok", "Err", "Console", "HeapAlloc", "_",
}

pub fn parse(source: &str) -> Result<Module> {
    crate::project::standalone(parse_at(source, 0, false)?)
}

pub(crate) struct Unit {
    pub module: Module,
    pub imports: Vec<Vec<Name>>,
}

/// Offset tokens before parsing so all spans, including insertion points
/// and related declarations, belong to the project's disjoint source map.
pub(crate) fn parse_at(source: &str, base: usize, project: bool) -> Result<Unit> {
    parse_mapped(source, project, |span| Span {
        start: base + span.start,
        end: base + span.end,
    })
}

/// Attribute SDK diagnostics to the user operation that linked the body.
pub(crate) fn parse_sdk(source: &str, anchor: Span) -> Result<Module> {
    #[cfg(test)]
    if let Some(module) = crate::sdk_audit::parse(source, anchor) {
        return module;
    }
    Ok(parse_mapped(source, false, |_| anchor)?.module)
}

/// Map lexer positions before parsing so insertion points, syntax errors and
/// expressions in executable examples use the original UTF-8 source ranges.
pub(crate) fn parse_mapped(
    source: &str,
    project: bool,
    map: impl Fn(Span) -> Span,
) -> Result<Unit> {
    let mut tokens = lex_for_parser(source).map_err(|mut e| {
        e.span = map(e.span);
        e
    })?;
    let (mut indentation, mut line) = (0usize, 0usize);
    let mut deep = false;
    for token in &mut tokens {
        token.span = map(token.span);
        match token.kind {
            Indent => indentation += 1,
            Dedent => indentation -= 1,
            Newline => line = 0,
            _ => line += 1,
        }
        // A suite can contain a full expression at its deepest point.
        // This estimate never changes which inputs the parser accepts.
        deep |= indentation * 4 + line >= 72;
    }
    crate::stack::run(deep, || parse_tokens(&tokens, project, deep))
}

fn parse_tokens(tokens: &[Token<'_>], project: bool, deep: bool) -> Result<Unit> {
    let mut imports = vec![];
    let mut access = std::collections::BTreeMap::new();
    let mut parser = Parser {
        tokens,
        pos: 0,
        pipe: None,
    };
    let mut constants = vec![];
    let mut restrictions = vec![];
    let mut errors = vec![];
    let mut effects = vec![];
    let mut enums = vec![];
    let mut records = vec![];
    let mut domains = vec![];
    let mut interfaces = vec![];
    let mut implementations = vec![];
    let mut functions = vec![];
    let mut entry = None;
    while parser.peek() != Eof {
        if parser.eat(Word("use")).is_some() {
            let mut path = vec![parser.path_name()?];
            if !project && path[0].text != "std" {
                return Err(path[0]
                    .span
                    .error("single files can import only standard modules"));
            }
            while parser.eat(Symbol(".")).is_some() {
                path.push(parser.path_name()?);
            }
            parser.expect(Newline)?;
            let grouped = parser.eat(Indent).is_some();
            for part in &path[..path.len() - usize::from(!grouped)] {
                if !part.text.is_ascii() {
                    return Err(part.span.error("package and module names must be ASCII"));
                }
            }
            if grouped {
                while parser.peek() != Dedent {
                    let mut member = path.clone();
                    let mut item = parser.path_name()?;
                    item.text = crate::nfc(&item.text).into_owned();
                    member.push(item);
                    imports.push(member);
                    parser.expect(Newline)?;
                }
                parser.expect(Dedent)?;
            } else {
                let item = path.last_mut().unwrap();
                item.text = crate::nfc(&item.text).into_owned();
                imports.push(path);
            }
            continue;
        }
        if let Some((span, visibility)) = parser.visibility() {
            let main =
                parser.peek() == Word("fn") && parser.tokens[parser.pos + 1].kind == Word("main");
            if !project && !main {
                return Err(span.error(format!(
                    "top-level '{}' requires a package. Omit it in a single-file script",
                    visibility.prefix().trim_end()
                )));
            }
            if !matches!(
                parser.peek(),
                Word(
                    "fn" | "interface"
                        | "type"
                        | "alias"
                        | "effects"
                        | "errors"
                        | "restrictions"
                        | "const"
                )
            ) {
                return Err(span.error(
                    "visibility requires fn, interface, type, alias, effects, errors, restrictions or const",
                ));
            }
            let offset = if parser.peek() == Word("interface")
                && parser.tokens[parser.pos + 1].kind == Word("type")
            {
                2
            } else {
                1
            };
            access.insert(parser.tokens[parser.pos + offset].span.start, visibility);
        }
        if parser.eat(Word("fn")).is_some() {
            let f = parser.function(None, false, false)?;
            if f.name.text == "main" {
                if access.contains_key(&f.name.span.start) {
                    return Err(f.name.span.issue(
                        crate::Code::ENTRY,
                        "the entry must be private. Declare 'fn main()' without 'pub' or 'pkg'",
                    ));
                }
                if !f.params.is_empty() || !f.generics.is_empty() || f.result != Type::Unit {
                    return Err(f.name.span.issue(
                        crate::Code::ENTRY,
                        "expected private 'fn main()' with Unit success and optional fails, uses and forbids",
                    ));
                }
                entry = Some(functions.len());
            }
            functions.push(f);
        } else if parser.eat(Word("const")).is_some() {
            let name = parser.binding_name()?;
            parser.expect(Symbol("="))?;
            constants.push((name, parser.expr(0, 0)?));
            parser.expect(Newline)?;
        } else if parser.eat(Word("restrictions")).is_some() {
            let name = parser.name()?;
            parser.expect(Symbol("="))?;
            restrictions.push((name, parser.effect_list()?));
        } else if parser.eat(Word("errors")).is_some() {
            let name = parser.name()?;
            parser.expect(Symbol("="))?;
            errors.push((name, parser.error_list()?));
        } else if parser.eat(Word("effects")).is_some() {
            let name = parser.name()?;
            parser.expect(Symbol("="))?;
            effects.push((name, parser.effect_list()?));
        } else if parser.eat(Word("alias")).is_some() {
            let name = parser.name()?;
            parser.expect(Symbol("="))?;
            domains.push(parser.domain(name, false)?);
        } else if parser.eat(Word("type")).is_some() {
            let name = parser.name()?;
            if parser.eat(Symbol("=")).is_some() {
                domains.push(parser.domain(name, true)?);
                continue;
            }
            let generics = parser.generics(None)?;
            parser.expect(Newline)?;
            parser.expect(Indent)?;
            if matches!(parser.tokens[parser.pos + 1].kind, Newline | Symbol("(")) {
                enums.push(parser.enumeration(name, generics)?);
                continue;
            }
            let mut fields = vec![];
            let mut init = Visibility::Private;
            while parser.peek() != Dedent {
                let visibility = parser.visibility().map(|(_, v)| v).unwrap_or_default();
                if visibility != Visibility::Private
                    && parser.peek() == Word("init")
                    && parser.tokens[parser.pos + 1].kind == Newline
                {
                    if init != Visibility::Private || !fields.is_empty() {
                        return Err(parser
                            .current()
                            .span
                            .error("declare init once before the fields"));
                    }
                    init = visibility;
                    parser.pos += 2;
                    continue;
                }
                let mutable = parser.eat(Word("mut")).is_some();
                let field = parser.binding_name()?;
                parser.expect(Symbol(":"))?;
                let ty = parser.ty()?;
                let default = if parser.eat(Symbol("=")).is_some() {
                    Some(parser.expr(0, 0)?)
                } else {
                    None
                };
                fields.push(Field {
                    name: field,
                    ty,
                    mutable,
                    visibility,
                    default,
                });
                parser.expect(Newline)?;
            }
            parser.expect(Dedent)?;
            records.push(Record {
                name,
                generics,
                init,
                fields,
            });
        } else if parser.eat(Word("interface")).is_some() {
            let type_level = parser.eat(Word("type")).is_some();
            let name = parser.name()?;
            let visibility = access.get(&name.span.start).copied().unwrap_or_default();
            parser.expect(Newline)?;
            parser.expect(Indent)?;
            let within = if parser.eat(Word("within")).is_some() {
                parser.effect_list()?
            } else {
                vec![]
            };
            let associated = parser.associated(false)?;
            if parser.peek() == Dedent {
                return Err(name.span.error("an interface requires a method"));
            }
            while parser.peek() != Dedent {
                parser.expect(Word("fn"))?;
                access.insert(parser.current().span.start, visibility);
                functions.push(parser.function(Some(name.clone()), type_level, true)?);
            }
            parser.expect(Dedent)?;
            interfaces.push(Interface {
                name,
                type_level,
                within,
                associated,
            });
        } else if parser.eat(Word("extend")).is_some() {
            let type_level = parser.eat(Word("type")).is_some();
            let owner = parser.name()?;
            let owner_params = parser.generics(None)?;
            let implementation = if parser.eat(Word("as")).is_some() {
                let interface = parser.type_name()?;
                Some(interface)
            } else {
                None
            };
            parser.expect(Newline)?;
            parser.expect(Indent)?;
            if let Some(interface) = &implementation {
                if !owner_params.is_empty() {
                    return Err(owner.span.issue(
                        crate::Code::TYPE,
                        "generic interface implementations are unsupported",
                    ));
                }
                let associated = parser.associated(true)?;
                let derive = parser.eat(Word("derive"));
                if let Some(at) = derive {
                    parser.expect(Newline)?;
                    if !associated.is_empty() || parser.peek() != Dedent {
                        return Err(at.error("derive must be the only item in the implementation"));
                    }
                }
                if derive.is_none() && parser.peek() == Dedent {
                    return Err(interface.span.error("an implementation requires a method"));
                }
                implementations.push(Implementation {
                    derive,
                    type_level,
                    owner: owner.clone(),
                    interface: interface.clone(),
                    associated,
                });
            }
            while parser.peek() != Dedent {
                let exported = (project && implementation.is_none())
                    .then(|| parser.visibility())
                    .flatten();
                parser.expect(Word("fn"))?;
                if let Some((_, visibility)) = exported {
                    access.insert(parser.current().span.start, visibility);
                }
                let mut function = parser.function(Some(owner.clone()), type_level, false)?;
                if !owner_params.is_empty() {
                    for var in &function.generics {
                        if let Some(previous) = owner_params.iter().find(|p| p.text == var.text) {
                            return Err(var
                                .span
                                .issue(crate::Code::DUPLICATE, "duplicate type parameter")
                                .note(previous.span, "first declared here"));
                        }
                    }
                    function.owner_parameters = owner_params.len();
                    function.generics.splice(..0, owner_params.iter().cloned());
                    if !type_level {
                        function.params[0].ty = Type::Applied(
                            owner.clone(),
                            owner_params.iter().cloned().map(Type::Named).collect(),
                        );
                    }
                }
                function.implementation = implementation.clone();
                functions.push(function);
            }
            parser.expect(Dedent)?;
        } else {
            return Err(parser.current().span.issue(
                crate::Code::ENTRY,
                "top-level execution is not allowed, move statements into 'fn main()'",
            ));
        }
    }
    Ok(Unit {
        imports,
        module: Module {
            access,
            origins: Default::default(),
            variant_imports: Default::default(),
            deep,
            constants,
            restrictions,
            errors,
            effects,
            enums,
            records,
            domains,
            interfaces,
            bound_only: Default::default(),
            implementations,
            functions,
            generated_from: None,
            entry,
        },
    })
}

struct Parser<'s> {
    tokens: &'s [Token<'s>],
    pos: usize,
    pipe: Option<(usize, Option<Span>)>,
}

impl<'s> Parser<'s> {
    fn current(&self) -> Token<'s> {
        self.tokens[self.pos]
    }

    fn peek(&self) -> TokenKind<'s> {
        self.current().kind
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

    fn visibility(&mut self) -> Option<(Span, Visibility)> {
        self.eat(Word("pub"))
            .map(|s| (s, Visibility::Public))
            .or_else(|| self.eat(Word("pkg")).map(|s| (s, Visibility::Package)))
    }

    fn path_name(&mut self) -> Result<Name> {
        let Token { kind, span } = self.current();
        let Word(word) = kind else {
            return Err(span.error("expected a name in use path"));
        };
        self.pos += 1;
        Ok(Name {
            text: word.to_owned(),
            span,
        })
    }

    fn name(&mut self) -> Result<Name> {
        let Token { kind, span } = self.current();
        let Word(word) = kind else {
            return Err(span.error(format!("expected a name, found {kind}")));
        };
        if reserved(word) {
            return Err(span.error(format!("'{word}' is reserved")));
        }
        self.pos += 1;
        Ok(Name {
            text: crate::nfc(word).into_owned(),
            span,
        })
    }

    fn binding_name(&mut self) -> Result<Name> {
        let name = self.name()?;
        if name.text.ends_with(['!', '?']) {
            return Err(name.span.error("a declaration requires a plain name"));
        }
        Ok(name)
    }

    fn type_name(&mut self) -> Result<Name> {
        let mut name = self.name()?;
        if self.eat(Symbol(".")).is_some() {
            let next = self.name()?;
            name.text.push('.');
            name.text.push_str(&next.text);
            name.span = name.span.through(next.span);
        }
        Ok(name)
    }

    fn generics(
        &mut self,
        mut bounds: Option<&mut std::collections::BTreeMap<String, Name>>,
    ) -> Result<Vec<Name>> {
        let mut parameters: Vec<Name> = vec![];
        if self.eat(Symbol("[")).is_some() {
            loop {
                let p = self.binding_name()?;
                if let Some(previous) = parameters.iter().find(|n| n.text == p.text) {
                    return Err(p
                        .span
                        .issue(crate::Code::DUPLICATE, "duplicate type parameter")
                        .note(previous.span, "first declared here"));
                }
                if let Some(map) = bounds.as_mut()
                    && self.eat(Symbol(":")).is_some()
                {
                    map.insert(p.text.clone(), self.type_name()?);
                }
                parameters.push(p);
                if self.eat(Symbol(",")).is_none() || self.peek() == Symbol("]") {
                    break;
                }
            }
            self.expect(Symbol("]"))?;
        }
        Ok(parameters)
    }

    fn enumeration(&mut self, name: Name, generics: Vec<Name>) -> Result<Enum> {
        let mut variants = vec![];
        let mut payloads = vec![];
        while self.peek() != Dedent {
            let variant = self.binding_name()?;
            let mut fields = vec![];
            if self.eat(Symbol("(")).is_some() {
                self.parameters(&mut fields, false)?;
                if fields.is_empty() {
                    return Err(variant.span.error("omit parentheses on an empty variant"));
                }
                let multiple = fields.len() > 1;
                if multiple && let Some(field) = fields.iter().find(|p| p.label_required) {
                    return Err(field.name.span.error("all fields of a multi-field variant require labels. Remove the '*' separator"));
                }
                let mut names = std::collections::BTreeSet::new();
                for p in &mut fields {
                    if p.access != Access::Value || p.default.is_some() {
                        return Err(p
                            .name
                            .span
                            .error("variant payloads must be values without defaults"));
                    }
                    // Multiple payloads are named fields, like record construction.
                    p.label_required |= multiple;
                    if !names.insert(&p.name.text) {
                        return Err(p
                            .name
                            .span
                            .issue(crate::Code::DUPLICATE, "duplicate payload name"));
                    }
                }
            }
            variants.push(variant);
            payloads.push(fields);
            self.expect(Newline)?;
        }
        self.expect(Dedent)?;
        Ok(Enum {
            name,
            generics,
            variants,
            payloads,
        })
    }

    fn type_arguments(&mut self) -> Result<Vec<Type>> {
        self.expect(Symbol("["))?;
        let mut args = vec![self.ty()?];
        while self.eat(Symbol(",")).is_some() && self.peek() != Symbol("]") {
            args.push(self.ty()?);
        }
        self.expect(Symbol("]"))?;
        Ok(args)
    }

    fn domain(&mut self, name: Name, nominal: bool) -> Result<Domain> {
        let base = self.ty()?;
        let validator = if self.eat(Word("where")).is_some() {
            let predicate = self.type_name()?;
            self.expect(Symbol("("))?;
            self.expect(Symbol("@"))?;
            self.expect(Symbol(")"))?;
            Some(predicate)
        } else {
            None
        };
        self.expect(Newline)?;
        Ok(Domain {
            name,
            nominal,
            base,
            validator,
        })
    }

    fn endpoint(&mut self) -> Result<i64> {
        let sign = self.eat(Symbol("-"));
        let at = self.current().span;
        let expr = match self.peek() {
            Number(_) => self.number(sign)?,
            Word("Int") if sign.is_none() => self.int_limit(at)?,
            _ => return Err(at.error("expected an integer interval endpoint")),
        };
        match expr.kind {
            Kind::Int(n) | Kind::IntLimit(n) => Ok(n),
            _ => Err(at.error("expected an integer interval endpoint")),
        }
    }

    fn ty(&mut self) -> Result<Type> {
        if self.peek() == Word("Int") && self.tokens[self.pos + 1].kind == Symbol("[") {
            let start = self.current().span;
            self.pos += 2;
            let lower = self.endpoint()?;
            self.expect(Symbol("..="))?;
            let upper = self.endpoint()?;
            let end = self.expect(Symbol("]"))?;
            return Ok(Type::Interval(start.through(end), lower, upper));
        }
        if let Some(span) = self.eat(Word("Map")) {
            return Ok(Type::Applied(
                Name {
                    text: "Map".into(),
                    span,
                },
                self.type_arguments()?,
            ));
        }
        if let Some(span) = self.eat(Word("Option")) {
            return Ok(Type::Applied(
                Name {
                    text: "Option".into(),
                    span,
                },
                self.type_arguments()?,
            ));
        }
        if let Some(span) = self.eat(Word("Result")) {
            self.expect(Symbol("["))?;
            let success = self.ty()?;
            self.expect(Symbol(","))?;
            let mut errors = vec![self.failure_name()?];
            while self.eat(Symbol("|")).is_some() {
                errors.push(self.failure_name()?);
            }
            self.eat(Symbol(","));
            self.expect(Symbol("]"))?;
            return Ok(Type::Result(span, Box::new(success), errors));
        }
        if let Word(name @ ("Array" | "Buffer" | "View")) = self.peek() {
            let span = self.current().span;
            self.pos += 1;
            let params = self.type_arguments()?;
            return Ok(match (name, params.as_slice()) {
                ("Array", [Type::Int]) => Type::ArrayInt,
                ("Array", [Type::Text]) => Type::ArrayText,
                ("Buffer", [Type::Int]) => Type::BufferInt,
                ("View", [Type::Int]) => Type::ViewInt,
                ("Buffer", [Type::Byte(_)]) => Type::BufferByte,
                ("View", [Type::Byte(_)]) => Type::ViewByte,
                _ => Type::Applied(
                    Name {
                        text: name.into(),
                        span,
                    },
                    params,
                ),
            });
        }
        let ty = match self.peek() {
            Word("Int") => Type::Int,
            Word("Float") => Type::Float,
            Word("Decimal") => Type::Decimal,
            Word("Byte") => Type::Byte(self.current().span),
            Word("String") => Type::Text,
            Word("Bool") => Type::Bool,
            Word("Unit") => Type::Unit,
            Word("Self") => Type::Named(Name {
                text: "Self".into(),
                span: self.current().span,
            }),
            Word(_) => {
                let n = self.type_name()?;
                return Ok(if self.peek() == Symbol("[") {
                    Type::Applied(n, self.type_arguments()?)
                } else {
                    Type::Named(n)
                });
            }
            other => {
                return Err(self
                    .current()
                    .span
                    .error(format!("expected a type, found {other}")));
            }
        };
        self.pos += 1;
        Ok(ty)
    }

    fn failure_name(&mut self) -> Result<Name> {
        if let Some(start) = self.eat(Word("Invalid")) {
            self.expect(Symbol("["))?;
            let target = self.type_name()?;
            let end = self.expect(Symbol("]"))?;
            return Ok(Name {
                text: format!("Invalid[{}]", target.text),
                span: start.through(end),
            });
        }
        if let Some(span) = self.eat(Word("Console")) {
            return Ok(Name {
                text: "Console".into(),
                span,
            });
        }
        self.type_name()
    }

    fn error_list(&mut self) -> Result<Vec<Name>> {
        let mut list = vec![self.failure_name()?];
        while self.eat(Symbol(",")).is_some() {
            list.push(self.failure_name()?);
        }
        self.expect(Newline)?;
        Ok(list)
    }

    fn effect_list(&mut self) -> Result<Vec<Name>> {
        let mut effects = vec![];
        loop {
            let mut name = if let Some(span) = self.eat(Word("Console")) {
                Name {
                    text: "Console".into(),
                    span,
                }
            } else if let Some(span) = self.eat(Word("HeapAlloc")) {
                Name {
                    text: "HeapAlloc".into(),
                    span,
                }
            } else {
                self.name()?
            };
            while self.eat(Symbol(".")).is_some() {
                let next = self.name()?;
                name.text.push('.');
                name.text.push_str(&next.text);
                name.span = name.span.through(next.span);
            }
            effects.push(name);
            if self.eat(Symbol(",")).is_none() {
                break;
            }
        }
        self.expect(Newline)?;
        Ok(effects)
    }

    fn parameters(&mut self, params: &mut Vec<Parameter>, anonymous: bool) -> Result<()> {
        let mut label_required = false;
        let mut labels = std::collections::BTreeMap::new();
        let mut first_default = None;
        if self.peek() != Symbol(")") {
            loop {
                if let Some(star) = self.eat(Symbol("*")) {
                    if label_required {
                        return Err(
                            star.error("a parameter list can contain only one '*' separator")
                        );
                    }
                    if self.eat(Symbol(",")).is_none() || self.peek() == Symbol(")") {
                        return Err(
                            star.error("write '*,' followed by a parameter that requires a label")
                        );
                    }
                    label_required = true;
                    continue;
                }
                let access = if self.eat(Word("mut")).is_some() {
                    Access::Mut
                } else if self.eat(Word("take")).is_some() {
                    Access::Take
                } else {
                    Access::Value
                };
                if let Some(at) = self.eat(Word("_")) {
                    return Err(at.error("remove '_' before a parameter. Ordinary parameters accept positional arguments. Use '*,' before the first required label"));
                }
                let label = self.binding_name()?;
                if let Some(prev) = labels.insert(label.text.clone(), label.span) {
                    return Err(label
                        .span
                        .issue(
                            crate::Code::DUPLICATE,
                            format!("duplicate parameter label '{}'", label.text),
                        )
                        .note(prev, "first label here"));
                }
                let param = if matches!(self.peek(), Word(_)) {
                    self.binding_name()?
                } else {
                    label.clone()
                };
                let ty = if anonymous && matches!(self.peek(), Symbol("," | ")" | "=")) {
                    Type::Infer(param.span)
                } else {
                    self.expect(Symbol(":"))?;
                    self.ty()?
                };
                let default = if let Some(at) = self.eat(Symbol("=")) {
                    if access != Access::Value {
                        return Err(at.error("only read-only parameters can have defaults"));
                    }
                    first_default.get_or_insert(at);
                    Some(self.expr(0, 0)?)
                } else {
                    if let Some(at) = first_default {
                        return Err(param
                            .span
                            .error("parameters after a default must also have defaults")
                            .note(at, "defaults start here"));
                    }
                    None
                };
                params.push(Parameter {
                    label: Some(label),
                    label_required,
                    default,
                    name: param,
                    access,
                    ty,
                });
                if self.eat(Symbol(",")).is_none() || self.peek() == Symbol(")") {
                    break;
                }
            }
        }
        self.expect(Symbol(")"))?;
        Ok(())
    }

    fn closure(&mut self, span: Span) -> Result<Expr> {
        self.expect(Symbol("("))?;
        let mut params = vec![];
        self.parameters(&mut params, true)?;
        let body = if self.eat(Symbol("=>")).is_some() {
            vec![self.expression_line()?]
        } else {
            self.suite()?
        };
        Ok(Expr {
            span,
            kind: Kind::Closure { params, body },
        })
    }

    fn associated(&mut self, binding: bool) -> Result<Vec<Associated>> {
        let mut members = vec![];
        let mut names = std::collections::BTreeMap::new();
        while let Word(keyword @ ("alias" | "errors" | "effects")) = self.peek() {
            self.pos += 1;
            let name = self.binding_name()?;
            if let Some(prev) = names.insert(name.text.clone(), name.span) {
                return Err(name
                    .span
                    .issue(crate::Code::DUPLICATE, "duplicate associated declaration")
                    .note(prev, "previous declaration"));
            }
            if binding {
                self.expect(Symbol("="))?;
            }
            let kind = if keyword == "effects" {
                if binding {
                    let members = if self.eat(Symbol("(")).is_some() {
                        self.expect(Symbol(")"))?;
                        self.expect(Newline)?;
                        vec![]
                    } else {
                        self.effect_list()?
                    };
                    AssociatedKind::Effects {
                        within: vec![],
                        value: Some(members),
                    }
                } else {
                    self.expect(Word("within"))?;
                    AssociatedKind::Effects {
                        within: self.effect_list()?,
                        value: None,
                    }
                }
            } else if keyword == "alias" {
                let ty = if binding { Some(self.ty()?) } else { None };
                self.expect(Newline)?;
                AssociatedKind::Alias(ty)
            } else if binding {
                AssociatedKind::Errors(self.error_list()?)
            } else {
                self.expect(Newline)?;
                AssociatedKind::Errors(vec![])
            };
            members.push(Associated { name, kind });
        }
        Ok(members)
    }

    fn function(
        &mut self,
        owner: Option<Name>,
        type_level: bool,
        requirement: bool,
    ) -> Result<Function> {
        let name = self.name()?;
        let mut bounds = Default::default();
        let generics = self.generics(Some(&mut bounds))?;
        self.expect(Symbol("("))?;
        let mut params = vec![];
        if let Some(target) = &owner
            && !type_level
        {
            params.push(Parameter {
                label: None,
                label_required: false,
                default: None,
                name: Name {
                    text: "@".into(),
                    span: name.span,
                },
                ty: Type::Named(target.clone()),
                access: if name.text.ends_with('!') {
                    Access::Mut
                } else {
                    Access::Value
                },
            });
        } else if name.text.ends_with('!') {
            return Err(name
                .span
                .error("only a method may declare a mutable receiver with !"));
        }
        self.parameters(&mut params, false)?;
        let mut result_span = None;
        let result = if name.text.ends_with('?') {
            if let Some(span) = self.eat(Symbol("->")) {
                let mut issue = span.error("a predicate already declares Bool with '?'");
                let start = self.tokens[self.pos - 2].span.end;
                let result = self.current();
                // A complete Bool annotation is redundant. Keep the arrow
                // diagnostic for conflicting types and synthetic SDK spans.
                if result.kind == Word("Bool")
                    && (self.tokens[self.pos + 1].kind == Newline
                        || !requirement && self.tokens[self.pos + 1].kind == Symbol("=>"))
                    && start <= span.start
                    && span.end == span.start + "->".len()
                    && span.end <= result.span.start
                    && result.span.end == result.span.start + "Bool".len()
                {
                    issue.message += ". Remove the redundant '-> Bool' annotation.";
                    return Err(issue.suggest_edit(
                        Span {
                            start,
                            end: result.span.end,
                        },
                        "",
                    ));
                }
                return Err(issue);
            }
            Type::Bool
        } else if self.eat(Symbol("->")).is_some() {
            let at = self.current().span;
            let ty = self.ty()?;
            result_span = Some(at.through(self.tokens[self.pos - 1].span));
            ty
        } else {
            Type::Unit
        };
        let mut function = Function {
            binding: None,
            owner_parameters: 0,
            generics,
            bounds,
            owner,
            implementation: None,
            name,
            params,
            result,
            result_span,
            fails: vec![],
            effects: vec![],
            forbids: vec![],
            body: vec![],
        };
        if !requirement && self.eat(Symbol("=>")).is_some() {
            function.body.push(self.expression_line()?);
            return Ok(function);
        }
        self.expect(Newline)?;
        if requirement && self.peek() != Indent {
            return Ok(function);
        }
        self.expect(Indent)?;
        let mut clauses = [None; CONTRACT_ORDER.len()];
        while let Word(name) = self.peek()
            && let Some(index) = CONTRACT_ORDER.iter().position(|&n| n == name)
        {
            let at = self.current().span;
            if let Some(previous) = clauses[index] {
                return Err(clause_error(
                    at,
                    name,
                    "duplicate",
                    format!("duplicate '{name}' clause, combine its entries with commas"),
                )
                .note(previous, format!("first '{name}' clause")));
            }
            if let Some((later, previous)) = clauses
                .iter()
                .enumerate()
                .skip(index + 1)
                .find_map(|(i, span)| span.map(|s| (CONTRACT_ORDER[i], s)))
            {
                return Err(clause_error(
                    at,
                    name,
                    "order",
                    format!("'{name}' must precede '{later}' in the function contract"),
                )
                .note(previous, format!("'{later}' clause starts here")));
            }
            self.pos += 1;
            clauses[index] = Some(at);
            match name {
                "fails" => function.fails = self.error_list()?,
                "uses" => function.effects = self.effect_list()?,
                "forbids" => function.forbids = self.effect_list()?,
                _ => unreachable!(),
            }
        }
        if requirement {
            self.expect(Dedent)?;
        } else {
            function.body = self.block()?;
        }
        Ok(function)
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
        if let Word(name) = self.peek()
            && CONTRACT_ORDER.contains(&name)
        {
            return Err(clause_error(
                self.current().span,
                name,
                "position",
                format!(
                    "'{name}' belongs immediately below the function signature, before the body"
                ),
            ));
        }
        if matches!(self.peek(), Word("break" | "continue" | "fail")) {
            return self.exit_line();
        }
        if let Some(span) = self.eat(Word("discard")) {
            return Ok(Expr {
                span,
                kind: Kind::Discard(Box::new(self.value()?)),
            });
        }
        // Assignment is a line form. Any writable target is a local or a
        // chain of fields, so the desugaring below never repeats a call.
        let assignment = self.tokens[self.pos..]
            .iter()
            .take_while(|t| t.kind != Newline)
            .any(|t| matches!(t.kind, Symbol("=" | "-=" | "+=" | "*=")));
        if assignment {
            return self.assignment();
        }
        self.value()
    }

    fn exit_line(&mut self) -> Result<Expr> {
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
        self.expect(Word("fail"))?;
        let error = Box::new(self.expr(0, 0)?);
        self.expect(Newline)?;
        Ok(Expr {
            span,
            kind: Kind::Fail(error),
        })
    }

    fn assignment(&mut self) -> Result<Expr> {
        let mode = if self.eat(Word("mut")).is_some() {
            Assignment::Mutable
        } else if self.eat(Word("let")).is_some() {
            Assignment::Immutable
        } else if self.eat(Word("const")).is_some() {
            Assignment::Constant
        } else {
            Assignment::Plain
        };
        let propagate = if mode == Assignment::Plain {
            self.eat(Word("try"))
        } else {
            None
        };
        let target = Box::new(self.prefix(1)?);
        if mode != Assignment::Plain
            && !matches!(&target.kind, Kind::Name(n) if n.text != "@" && !n.text.ends_with(['!', '?']))
        {
            return Err(target.span.error("a declaration requires a plain name"));
        }
        let annotation = if matches!(mode, Assignment::Immutable | Assignment::Mutable)
            && self.eat(Symbol(":")).is_some()
        {
            Some(Box::new(self.ty()?))
        } else {
            None
        };
        let operator = self.current();
        let value = match operator.kind {
            Symbol("=") if propagate.is_none() => {
                self.pos += 1;
                self.value()?
            }
            Symbol("-=" | "+=" | "*=") if mode == Assignment::Plain => {
                let Some(at) = propagate else {
                    return Err(operator.span.error(format!(
                        "checked update requires 'try name {} value'",
                        match operator.kind {
                            Symbol(s) => s,
                            _ => unreachable!(),
                        }
                    )));
                };
                self.pos += 1;
                let op = match operator.kind {
                    Symbol("-=") => Op::Sub,
                    Symbol("+=") => Op::Add,
                    _ => Op::Mul,
                };
                let right = Box::new(self.expr(0, 0)?);
                self.expect(Newline)?;
                let operation = Expr {
                    span: operator.span,
                    kind: Kind::Binary {
                        op,
                        left: target.clone(),
                        right,
                    },
                };
                Expr {
                    span: at,
                    kind: Kind::Try(Box::new(operation)),
                }
            }
            _ => {
                return Err(operator
                    .span
                    .error("expected assignment to a local or field"));
            }
        };
        Ok(Expr {
            span: target.span,
            kind: Kind::Assign {
                annotation,
                mode: if propagate.is_some() {
                    Assignment::Update
                } else {
                    mode
                },
                target,
                value: Box::new(value),
            },
        })
    }

    // A block expression consumes its own final newline and dedent.
    fn value(&mut self) -> Result<Expr> {
        if let Some(span) = self.eat(Word("fn")) {
            return self.closure(span);
        }
        if matches!(self.peek(), Word("loop" | "while" | "for")) {
            return self.loop_expr();
        }
        if let Some(span) = self.eat(Word("if")) {
            return self.if_expr(span);
        }
        if let Some(span) = self.eat(Word("match")) {
            return self.match_expr(span);
        }
        self.expression_line()
    }

    fn expression_line(&mut self) -> Result<Expr> {
        let mut value = self.expr(0, 0)?;
        self.expect(Newline)?;
        if self.peek() == Indent && self.tokens[self.pos + 1].kind == Symbol("|>") {
            self.pos += 1;
            while self.peek() != Dedent {
                let at = self.expect(Symbol("|>"))?;
                value = self.stage(value, at, 0)?;
                self.expect(Newline)?;
            }
            self.pos += 1;
        }
        Ok(value)
    }

    fn loop_expr(&mut self) -> Result<Expr> {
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
        Ok(Expr {
            span,
            kind: Kind::Loop {
                control,
                body,
                otherwise,
            },
        })
    }

    fn if_expr(&mut self, span: Span) -> Result<Expr> {
        let condition = Box::new(self.expr(0, 0)?);
        let then = self.suite()?;
        let otherwise = if self.eat(Word("else")).is_some() {
            self.suite()?
        } else {
            vec![]
        };
        Ok(Expr {
            span,
            kind: Kind::If {
                condition,
                then,
                otherwise,
            },
        })
    }

    fn match_expr(&mut self, span: Span) -> Result<Expr> {
        let value = Box::new(self.expr(0, 0)?);
        self.expect(Newline)?;
        self.expect(Indent)?;
        let mut arms = vec![];
        let mut result = [false; 2];
        let mut simple = [None; 2];
        while self.peek() != Dedent {
            let pattern = self.pattern()?;
            let n = &pattern.name;
            if n.text == "_" {
                return Err(n.span.issue(
                    crate::Code::CONTROL,
                    "a closed match must name each outer variant, no wildcard is allowed",
                ));
            }
            if matches!(n.text.as_str(), "Ok" | "Err") {
                let i = usize::from(n.text == "Err");
                result[i] = true;
                if pattern.fields.len() == 1
                    && (pattern.fields[0].1.binding() || pattern.fields[0].1.name.text == "_")
                    && let Some(original) = simple[i].replace(n.span)
                {
                    return Err(n
                        .span
                        .error(format!("duplicate {} arm", n.text))
                        .note(original, "first arm here"));
                }
            }
            arms.push((pattern, self.arm_body()?));
        }
        self.expect(Dedent)?;
        if result[0] != result[1] {
            let name = if result[0] { "Err" } else { "Ok" };
            return Err(span
                .issue(
                    crate::Code::EXHAUSTIVE,
                    format!("non-exhaustive match: missing {name} arm"),
                )
                .with(serde_json::json!({"missingCases":[name]})));
        }
        Ok(Expr {
            span,
            kind: Kind::Switch { value, arms },
        })
    }

    fn pattern(&mut self) -> Result<Pattern> {
        let name = match self.peek() {
            Word(n @ ("_" | "Ok" | "Err" | "Some" | "None")) => {
                let span = self.current().span;
                self.pos += 1;
                Name {
                    text: n.into(),
                    span,
                }
            }
            Word("Invalid") => self.failure_name()?,
            Word(_) if self.tokens[self.pos + 1].kind == Symbol(".") => self.type_name()?,
            _ => self.binding_name()?,
        };
        let mut fields = vec![];
        if self.eat(Symbol("(")).is_some() {
            loop {
                let label = if matches!(self.peek(), Word(_))
                    && self.tokens[self.pos + 1].kind == Symbol(":")
                {
                    let n = self.binding_name()?;
                    self.expect(Symbol(":"))?;
                    Some(n)
                } else {
                    None
                };
                fields.push((label, self.pattern()?));
                if self.eat(Symbol(",")).is_none() || self.peek() == Symbol(")") {
                    break;
                }
            }
            self.expect(Symbol(")"))?;
        }
        Ok(Pattern { name, fields })
    }

    fn arm_body(&mut self) -> Result<Block> {
        self.expect(Symbol("->"))?;
        if self.peek() == Newline {
            self.suite()
        } else {
            Ok(vec![self.line()?])
        }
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
            if minimum == 0
                && let Some(at) = self.eat(Symbol("|>"))
            {
                left = self.stage(left, at, depth)?;
                continue;
            }
            if minimum <= 7 && self.eat(Word("as")).is_some() {
                let view = self.type_name()?;
                left = Expr {
                    span: left.span.through(view.span),
                    kind: Kind::As(Box::new(left), view),
                };
                continue;
            }
            if self.peek() == Symbol("|")
                && self.tokens[self.pos + 1].kind == Symbol("|")
                && self.current().span.end == self.tokens[self.pos + 1].span.start
            {
                return Err(crate::lexer::logical_error(
                    self.current().span.start,
                    "||",
                    "or",
                ));
            }
            if let Word(word @ ("and" | "or")) = self.peek() {
                let is_or = word == "or";
                let precedence = if is_or { 1 } else { 2 };
                if precedence < minimum {
                    break;
                }
                let span = self.current().span;
                self.pos += 1;
                let right = self.expr(precedence + 1, depth + 1)?;
                // Preserve the ordinary control-flow proof and evaluate the
                // left operand once, including uses, failures and transfers.
                let short = Expr {
                    span,
                    kind: Kind::Bool(is_or),
                };
                let (yes, no) = if is_or {
                    (short, right)
                } else {
                    (right, short)
                };
                left = Expr {
                    span,
                    kind: Kind::If {
                        condition: Box::new(left),
                        then: vec![yes],
                        otherwise: vec![no],
                    },
                };
                continue;
            }
            let (op, precedence) = match self.peek() {
                Symbol("==") => (Op::Equal, 3),
                Symbol("<=") => (Op::LessEqual, 4),
                Symbol(">=") => (Op::GreaterEqual, 4),
                Symbol("<") => (Op::Less, 4),
                Symbol(">") => (Op::Greater, 4),
                Symbol("+") => (Op::Add, 5),
                Symbol("-") => (Op::Sub, 5),
                Symbol("*") => (Op::Mul, 6),
                Symbol("/") => (Op::Div, 6),
                Symbol("//") => (Op::Floor, 6),
                Symbol("%") => (Op::Mod, 6),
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

    fn stage(&mut self, input: Expr, at: Span, depth: usize) -> Result<Expr> {
        let outer = self.pipe.replace((at.start, None));
        let stage = self.expr(1, depth + 1)?;
        let (_, placeholder) = std::mem::replace(&mut self.pipe, outer).unwrap();
        let Some(span) = placeholder else {
            return Err(at.error("a pipeline stage requires exactly one '$' input"));
        };
        // This private spelling cannot occur in source. Nested stages get
        // independent slots even in the same argument list.
        let name = Name {
            text: format!("${}", at.start),
            span,
        };
        if !Self::call_slot(&stage, &name) {
            return Err(span.error("use '$' as a call argument or method receiver"));
        }
        // A chain is one flat sequence. Its length never increases the
        // recursive depth of checking, ownership analysis or code generation.
        let (mut body, input) = match input.kind {
            Kind::Sequence(mut body) => {
                let last = body.pop().unwrap();
                (body, last)
            }
            _ => (vec![], input),
        };
        let binding = Expr {
            span: at,
            kind: Kind::Assign {
                annotation: None,
                mode: Assignment::Immutable,
                target: Box::new(Expr {
                    span,
                    kind: Kind::Name(name),
                }),
                value: Box::new(input),
            },
        };
        body.extend([binding, stage]);
        Ok(Expr {
            span: at,
            kind: Kind::Sequence(body),
        })
    }

    fn call_slot(expr: &Expr, input: &Name) -> bool {
        fn direct(expr: &Expr, input: &Name) -> bool {
            match &expr.kind {
                Kind::Name(name) => name == input,
                Kind::Try(x) | Kind::Take(x) => direct(x, input),
                _ => Parser::call_slot(expr, input),
            }
        }
        match &expr.kind {
            Kind::Call { receiver, args, .. } => {
                receiver.as_ref().is_some_and(|r| direct(r, input))
                    || args.iter().any(|arg| direct(&arg.value, input))
            }
            Kind::Try(inner) => Self::call_slot(inner, input),
            _ => false,
        }
    }

    fn prefix(&mut self, depth: usize) -> Result<Expr> {
        let start = self.current().span;
        let mut value = self.atom(depth)?;
        while self.eat(Symbol(".")).is_some() {
            let name = self.name()?;
            value = self.member(start, value, name, depth)?;
        }
        // In a compact comparison like x!=y, the lexer takes ! as a
        // word suffix. Keep that spelling available outside expressions.
        if self.peek() == Symbol("=")
            && let Kind::Name(name) | Kind::Field(_, name) = &value.kind
            && name.text.ends_with('!')
            && name.span.start < name.span.end
            && name.span.end == self.current().span.start
        {
            return Err(crate::lexer::inequality_error(name.span.end - 1));
        }
        if self.peek() == Symbol("[")
            && let Some(error) = self.subscript(self.pos)
        {
            return Err(error);
        }
        Ok(value)
    }

    // Only inspect failed calls or a bracket after a complete value. Keep
    // the original type diagnostic for malformed calls such as f[0](x).
    fn subscript(&self, start: usize) -> Option<crate::Diagnostic> {
        let mut depth = 0;
        for (index, token) in self.tokens.iter().enumerate().skip(start) {
            match token.kind {
                Symbol("[") => depth += 1,
                Symbol("]") => {
                    depth -= 1;
                    if depth == 0 {
                        let message = match self.tokens.get(index + 1)?.kind {
                            Symbol("(") => return None,
                            Symbol("=" | "-=" | "+=" | "*=") => {
                                "Panda has no subscript assignment. Use set!(...) on a mutable array or map"
                            }
                            _ => {
                                "Panda has no subscripts. Array and map reads use get(...) and return Option. A call must follow type arguments"
                            }
                        };
                        return Some(self.tokens[start].span.through(token.span).error(message));
                    }
                }
                Newline | Eof => break,
                _ => {}
            }
        }
        None
    }

    fn member(&mut self, start: Span, receiver: Expr, name: Name, depth: usize) -> Result<Expr> {
        // A missing do belongs before the entire call, including its receiver.
        let span = if matches!(self.peek(), Symbol("(" | "[")) {
            start.through(name.span)
        } else {
            name.span
        };
        let kind = if matches!(self.peek(), Symbol("(" | "[")) {
            self.call(Some(Box::new(receiver)), name, depth)?
        } else {
            Kind::Field(Box::new(receiver), name)
        };
        Ok(Expr { span, kind })
    }

    fn call(&mut self, receiver: Option<Box<Expr>>, name: Name, depth: usize) -> Result<Kind> {
        let type_args = if self.peek() == Symbol("[") {
            let start = self.pos;
            let args = self.type_arguments();
            if (args.is_err() || self.peek() != Symbol("("))
                && let Some(error) = self.subscript(start)
            {
                return Err(error);
            }
            args?
        } else {
            vec![]
        };
        self.expect(Symbol("("))?;
        let mut args = vec![];
        if self.peek() != Symbol(")") {
            loop {
                let label = if matches!(self.peek(), Word(_))
                    && self.tokens[self.pos + 1].kind == Symbol(":")
                {
                    let label = self.binding_name()?;
                    self.expect(Symbol(":"))?;
                    Some(label)
                } else {
                    None
                };
                if matches!(self.peek(), Word("_") | Symbol(",")) {
                    return Err(self.current().span.error("expected an argument expression. To skip defaults, write the next argument with its label"));
                }
                if self.peek() == Symbol("*") {
                    return Err(self
                        .current()
                        .span
                        .error("'*' belongs in a declaration. Supply the argument by label"));
                }
                args.push(Argument {
                    label,
                    start: self.current().span.start,
                    range_end: false,
                    marker: self.eat(Word("mut")),
                    value: self.expr(0, depth)?,
                });
                if args.len() == 1 && name.text == "view" && self.eat(Symbol("..")).is_some() {
                    args.push(Argument {
                        label: None,
                        start: self.current().span.start,
                        range_end: true,
                        marker: None,
                        value: self.expr(0, depth)?,
                    });
                    break;
                }
                if self.eat(Symbol(",")).is_none() || self.peek() == Symbol(")") {
                    break;
                }
            }
        }
        let end = self.expect(Symbol(")"))?.end;
        Ok(Kind::Call {
            type_args,
            receiver,
            end,
            chain_end: (self.peek() == Symbol(".")).then_some(end),
            name,
            marker: None,
            args,
        })
    }

    fn atom(&mut self, depth: usize) -> Result<Expr> {
        let Token { kind, span } = self.current();
        let kind = match kind {
            Symbol("$") => {
                self.pos += 1;
                let Some((id, slot)) = &mut self.pipe else {
                    return Err(span.error("'$' is only valid in a pipeline stage"));
                };
                if let Some(first) = slot.replace(span) {
                    return Err(span
                        .error("a pipeline stage requires exactly one '$' input")
                        .note(first, "first input here"));
                }
                Kind::Name(Name {
                    text: format!("${id}"),
                    span,
                })
            }
            Word("take" | "try") => {
                self.pos += 1;
                let value = Box::new(self.expr(7, depth)?);
                if kind == Word("try") {
                    Kind::Try(value)
                } else {
                    Kind::Take(value)
                }
            }
            Word("true" | "false") => {
                self.pos += 1;
                Kind::Bool(kind == Word("true"))
            }
            Word(word @ ("None" | "HalfEven")) => {
                self.pos += 1;
                Kind::Name(Name {
                    text: word.into(),
                    span,
                })
            }
            Word("Int") if self.tokens[self.pos + 1].kind == Symbol(".") => {
                return self.int_limit(span);
            }
            Word(
                word @ ("Array" | "Buffer" | "Some" | "Ok" | "Err" | "Map" | "Int" | "Float"
                | "Decimal"),
            ) => {
                self.pos += 1;
                self.call(
                    None,
                    Name {
                        text: word.into(),
                        span,
                    },
                    depth,
                )?
            }
            Symbol("[") => self.array(depth)?,
            Number(_) => return self.number(None),
            Json(raw) => {
                self.pos += 1;
                Kind::Text(crate::lexer::literal::compact(raw))
            }
            Quoted(raw) => {
                self.pos += 1;
                Kind::Text(crate::lexer::unquote(raw))
            }
            Symbol("-") => return self.negate(span, depth),
            Symbol("(") => return self.group(span, depth),
            Word("do") => return self.effectful(span, depth),
            Symbol("@") => return self.receiver(span, depth),
            Word(_) => {
                let name = self.name()?;
                if matches!(self.peek(), Symbol("(" | "[")) {
                    self.call(None, name, depth)?
                } else {
                    Kind::Name(name)
                }
            }
            _ => return Err(span.error(format!("expected an expression, found {kind}"))),
        };
        Ok(Expr { span, kind })
    }

    fn int_limit(&mut self, span: Span) -> Result<Expr> {
        self.pos += 1;
        self.expect(Symbol("."))?;
        let n = match self.peek() {
            Word("min") => i64::MIN,
            Word("max") => i64::MAX,
            _ => return Err(self.current().span.error("expected Int.min or Int.max")),
        };
        self.pos += 1;
        Ok(Expr {
            span,
            kind: Kind::IntLimit(n),
        })
    }

    fn negate(&mut self, span: Span, depth: usize) -> Result<Expr> {
        self.pos += 1;
        if matches!(self.peek(), Number(_)) {
            return self.number(Some(span));
        }
        let right = Box::new(self.expr(7, depth)?);
        let left = Box::new(Expr {
            span,
            kind: Kind::Int(0),
        });
        Ok(Expr {
            span,
            kind: Kind::Binary {
                op: Op::Sub,
                left,
                right,
            },
        })
    }

    fn group(&mut self, span: Span, depth: usize) -> Result<Expr> {
        self.pos += 1;
        if self.eat(Symbol(")")).is_some() {
            return Ok(Expr {
                span,
                kind: Kind::Unit,
            });
        }
        let inner = self.expr(0, depth)?;
        self.expect(Symbol(")"))?;
        Ok(inner)
    }

    fn array(&mut self, depth: usize) -> Result<Kind> {
        self.pos += 1;
        let mut values = Vec::new();
        if self.peek() != Symbol("]") {
            loop {
                values.push(self.expr(0, depth)?);
                if self.eat(Symbol(",")).is_none() || self.peek() == Symbol("]") {
                    break;
                }
            }
        }
        self.expect(Symbol("]"))?;
        if values
            .iter()
            .all(|e| matches!(e.kind, Kind::Int(_) | Kind::IntLimit(_)))
        {
            Ok(Kind::Array(
                values
                    .into_iter()
                    .map(|e| {
                        if let Kind::Int(n) | Kind::IntLimit(n) = e.kind {
                            n
                        } else {
                            unreachable!()
                        }
                    })
                    .collect(),
            ))
        } else {
            Ok(Kind::Elements(values))
        }
    }

    fn effectful(&mut self, span: Span, depth: usize) -> Result<Expr> {
        self.pos += 1;
        let mut value = self.expr(7, depth)?;
        let Kind::Call { marker, .. } = &mut value.kind else {
            return Err(span.error("do requires a call"));
        };
        if marker.replace(span).is_some() {
            return Err(span.error("duplicate do"));
        }
        Ok(value)
    }

    fn receiver(&mut self, span: Span, depth: usize) -> Result<Expr> {
        self.pos += 1;
        let receiver = Expr {
            span,
            kind: Kind::Name(Name {
                span,
                text: "@".into(),
            }),
        };
        if matches!(self.peek(), Word(_)) {
            let name = self.name()?;
            return self.member(span, receiver, name, depth);
        }
        Ok(receiver)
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
        if let Some(digits) = text.strip_suffix('d') {
            let span = sign.map_or(span, |at| at.through(span));
            let value = crate::decimal::Decimal::parse(digits,sign.is_some())
                .map_err(|_| span.issue(crate::Code::LITERAL,"Decimal literal requires at most 34 significant digits and a scale of 0 through 34"))?;
            return Ok(Expr {
                span,
                kind: Kind::Decimal(value.0),
            });
        }
        if text.contains(['.', 'e', 'E']) {
            let span = sign.map_or(span, |at| at.through(span));
            let value = text
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| {
                    span.issue(
                        crate::Code::LITERAL,
                        "literal outside the finite Float range",
                    )
                })?;
            let value = if sign.is_some() { -value } else { value };
            return Ok(Expr {
                span,
                kind: Kind::Float(value.to_bits()),
            });
        }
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
