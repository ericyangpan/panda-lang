//! Resolve imports in two passes. Qualified names preserve nominal identity
//! across modules while local variables, fields and methods keep their syntax.
use super::{Project, Source};
use crate::{
    Code, Span,
    ast::{self, Kind, Name, Type},
    check,
    diagnostic::Result,
    ir, ownership,
    parser::{self, Unit},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Linked {
    pub module: ast::Module,
    pub public: BTreeSet<usize>,
}

#[derive(Clone)]
struct Symbol {
    id: String,
    span: Span,
    public: bool,
    constant: bool,
    variants: Vec<Name>,
}

type Symbols = BTreeMap<String, Symbol>;

fn declarations(source: &Source, unit: &Unit) -> Result<Symbols> {
    let mut symbols = Symbols::new();
    let mut declare = |name: &Name, variants: &[Name], constant| -> Result<()> {
        if matches!(
            name.text.as_str(),
            "print" | "read_stdin" | "Clock" | "Network" | "pub" | "use"
        ) || crate::records::builtin_error(&name.text)
        {
            return Err(name.span.issue(
                Code::DUPLICATE,
                format!("'{}' is reserved in a project", name.text),
            ));
        }
        let symbol = Symbol {
            id: format!("{}.{}.{}", source.package, source.module, name.text),
            span: name.span,
            public: unit.public.contains(&name.span.start),
            constant,
            variants: variants.to_vec(),
        };
        if let Some(prev) = symbols.insert(name.text.clone(), symbol) {
            return Err(duplicate(name, prev.span));
        }
        Ok(())
    };
    for (name, _) in &unit.module.constants {
        declare(name, &[], true)?;
    }
    for record in &unit.module.records {
        declare(&record.name, &[], false)?;
    }
    for decl in &unit.module.enums {
        declare(&decl.name, &decl.variants, false)?;
    }
    for (name, _) in &unit.module.effects {
        declare(name, &[], false)?;
    }
    for f in &unit.module.functions {
        if f.owner.is_none() {
            declare(&f.name, &[], false)?;
        }
    }
    Ok(symbols)
}

fn duplicate(name: &Name, first: Span) -> crate::Diagnostic {
    name.span
        .issue(
            Code::DUPLICATE,
            format!("ambiguous or duplicate name '{}'", name.text),
        )
        .note(first, "first declared here")
}

/// Body references independent of type checking remain available during a
/// contract migration even when one affected call is no longer well typed.
pub(super) struct Reference {
    pub from: String,
    pub to: String,
    pub kind: &'static str,
    pub span: Span,
}

struct Scope<'a> {
    refs: Option<&'a mut Vec<Reference>>,
    caller: String,
    symbols: Symbols,
    variants: BTreeMap<String, Name>,
}

impl<'a> Scope<'a> {
    fn new(symbols: Symbols, refs: Option<&'a mut Vec<Reference>>) -> Result<Self> {
        let mut variants = BTreeMap::new();
        for sym in symbols.values() {
            for variant in &sym.variants {
                if crate::records::builtin_error(&variant.text) {
                    return Err(variant
                        .span
                        .issue(Code::DUPLICATE, "built-in error variant is reserved"));
                }
                let canonical = Name {
                    text: format!("{}.{}", sym.id, variant.text),
                    span: variant.span,
                };
                if let Some(prev) = variants.insert(variant.text.clone(), canonical) {
                    return Err(duplicate(variant, prev.span));
                }
            }
        }
        Ok(Self {
            symbols,
            variants,
            refs,
            caller: String::new(),
        })
    }

    fn qualify(&self, name: &mut Name) {
        if let Some(symbol) = self.symbols.get(&name.text) {
            name.text.clone_from(&symbol.id);
        }
    }

    fn value_name(&mut self, name: &mut Name) {
        if let Some(symbol) = self.symbols.get(&name.text).filter(|s| s.constant) {
            name.text.clone_from(&symbol.id);
            if let Some(refs) = &mut self.refs {
                refs.push(Reference {
                    from: self.caller.clone(),
                    to: name.text.clone(),
                    kind: "constant",
                    span: name.span,
                });
            }
        } else {
            self.variant(name);
        }
    }

    fn variant(&mut self, name: &mut Name) {
        if let Some(case) = self.variants.get(&name.text) {
            name.text.clone_from(&case.text);
            if let Some(refs) = &mut self.refs
                && !self.caller.is_empty()
            {
                refs.push(Reference {
                    from: self.caller.clone(),
                    to: case.text.rsplit_once('.').unwrap().0.to_owned(),
                    kind: "variant",
                    span: name.span,
                });
            }
        }
    }

    fn type_name(&self, name: &mut Name, public: bool) -> Result<()> {
        if let Some(symbol) = self.symbols.get(&name.text) {
            if public && !symbol.public {
                return Err(name
                    .span
                    .issue(
                        Code::PRIVATE,
                        format!("public contract exposes private type '{}'", name.text),
                    )
                    .note(symbol.span, "declared here"));
            }
            name.text.clone_from(&symbol.id);
        }
        Ok(())
    }

    fn ty(&self, ty: &mut Type, public: bool) -> Result<()> {
        match ty {
            Type::Named(name) => self.type_name(name, public)?,
            Type::Result(_, inner, errors) => {
                self.ty(inner, public)?;
                for name in errors {
                    self.type_name(name, public)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn effects(&self, names: &mut [Name]) -> Result<()> {
        for name in names {
            // A dotted capability is a built-in, never an implicit import.
            if name.text.matches('.').count() > 1 {
                return Err(name
                    .span
                    .issue(Code::IMPORT, "import an effect alias with use"));
            }
            self.qualify(name);
        }
        Ok(())
    }

    fn module(&mut self, source: &Source, unit: &mut Unit) -> Result<()> {
        let ast = &mut unit.module;
        for (name, expr) in &mut ast.constants {
            self.qualify(name);
            self.caller.clone_from(&name.text);
            self.expr(expr);
            self.caller.clear();
        }
        for record in &mut ast.records {
            self.qualify(&mut record.name);
            for (_, ty) in &mut record.fields {
                self.ty(ty, unit.public.contains(&record.name.span.start))?;
            }
        }
        for decl in &mut ast.enums {
            self.qualify(&mut decl.name);
            for variant in &mut decl.variants {
                self.variant(variant);
            }
        }
        for (name, members) in &mut ast.effects {
            self.qualify(name);
            self.effects(members)?;
        }
        for f in &mut ast.functions {
            let public = unit.public.contains(&f.name.span.start);
            if let Some(owner) = &mut f.owner {
                let local = self.symbols.get(&owner.text).is_some_and(|s| {
                    (source.base..=source.base + source.text.len()).contains(&s.span.start)
                });
                if !local {
                    return Err(owner.span.issue(
                        Code::IMPORT,
                        "extend requires a type declared in this module",
                    ));
                }
                self.type_name(owner, public)?;
            } else {
                self.qualify(&mut f.name);
            }
            for p in &mut f.params {
                self.value_name(&mut p.name);
                self.ty(&mut p.ty, public)?;
            }
            self.ty(&mut f.result, public)?;
            for name in &mut f.fails {
                self.type_name(name, public)?;
            }
            self.effects(&mut f.effects)?;
            if self.refs.is_some() {
                self.caller = check::key(f);
            }
            self.block(&mut f.body);
            self.caller.clear();
        }
        Ok(())
    }

    fn block(&mut self, block: &mut ast::Block) {
        for expr in block {
            self.expr(expr);
        }
    }

    fn expr(&mut self, expr: &mut ast::Expr) {
        match &mut expr.kind {
            Kind::Closure { params, body } => {
                for p in params {
                    self.value_name(&mut p.name);
                    // Local parameter types are never exposed by this declaration.
                    self.ty(&mut p.ty, false)
                        .expect("private types need no public access check");
                }
                self.block(body);
            }
            Kind::Sequence(body) => self.block(body),
            Kind::Name(n) => self.value_name(n),
            Kind::Call {
                receiver,
                name,
                args,
                ..
            } => {
                if let Some(r) = receiver {
                    self.expr(r);
                } else {
                    self.qualify(name);
                    if let Some(refs) = &mut self.refs
                        && name.text.contains('.')
                    {
                        refs.push(Reference {
                            from: self.caller.clone(),
                            to: name.text.clone(),
                            kind: "call",
                            span: name.span,
                        });
                    }
                }
                for a in args {
                    self.expr(&mut a.value);
                }
            }
            Kind::Field(x, _)
            | Kind::Try(x)
            | Kind::Discard(x)
            | Kind::Fail(x)
            | Kind::Take(x)
            | Kind::Break(Some(x)) => self.expr(x),
            Kind::Assign {
                target: left,
                value: right,
                ..
            }
            | Kind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            Kind::Loop {
                control,
                body,
                otherwise,
            } => {
                match control {
                    ast::Loop::For(name, x) => {
                        self.value_name(name);
                        self.expr(x);
                    }
                    ast::Loop::While(x) => self.expr(x),
                    ast::Loop::Forever => {}
                }
                self.block(body);
                self.block(otherwise);
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                self.expr(condition);
                self.block(then);
                self.block(otherwise);
            }
            Kind::Switch { value, arms } => {
                self.expr(value);
                for (pattern, body) in arms {
                    self.variant(pattern);
                    self.block(body);
                }
            }
            Kind::Match {
                value,
                binding,
                error,
                ok,
                err,
            } => {
                self.expr(value);
                if let Some(n) = binding {
                    self.value_name(n);
                }
                if let Some(n) = error {
                    self.value_name(n);
                }
                self.block(ok);
                self.block(err);
            }
            Kind::Int(_)
            | Kind::Text(_)
            | Kind::Bool(_)
            | Kind::Unit
            | Kind::Array(_)
            | Kind::Continue
            | Kind::Break(None) => {}
        }
    }
}

impl Project {
    pub(super) fn link(&self) -> Result<Linked> {
        self.resolve_names(None, false)
    }

    pub(super) fn resolve_names(
        &self,
        mut refs: Option<&mut Vec<Reference>>,
        allow_broken_imports: bool,
    ) -> Result<Linked> {
        if self.packages.is_empty() {
            return Ok(Linked {
                module: crate::parse(&self.sources[0].text)?,
                public: BTreeSet::new(),
            });
        }
        let mut table = BTreeMap::new();
        let mut units = vec![];
        for source in &self.sources {
            let unit = parser::parse_at(&source.text, source.base, true)?;
            if let Some(id) = unit.module.entry
                && source.module != "main"
            {
                return Err(unit.module.functions[id].name.span.issue(
                    Code::ENTRY,
                    "only the root src/main.pnd module of a package can declare an entry",
                ));
            }
            table.insert(
                (&source.package, &source.module),
                declarations(source, &unit)?,
            );
            units.push(unit);
        }
        let mut module = ast::Module::default();
        let mut public = BTreeSet::new();
        for (source, mut unit) in self.sources.iter().zip(units) {
            let key = (&source.package, &source.module);
            let mut scope = table[&key].clone();
            for path in &unit.imports {
                let (pkg, file, name) = match &path[..] {
                    [file, name] => (&source.package, &file.text, name),
                    [pkg, file, name] => {
                        if !self.packages[&source.package].depends_on(&pkg.text) {
                            return Err(pkg.span.issue(
                                Code::IMPORT,
                                format!("'{}' is not a direct dependency", pkg.text),
                            ));
                        }
                        (&pkg.text, &file.text, name)
                    }
                    _ => unreachable!("parser checks import length"),
                };
                let Some(symbol) = table.get(&(pkg, file)).and_then(|s| s.get(&name.text)) else {
                    if allow_broken_imports {
                        continue;
                    }
                    return Err(name.span.issue(
                        Code::IMPORT,
                        format!("unknown import '{pkg}.{file}.{}'", name.text),
                    ));
                };
                if !symbol.public && !allow_broken_imports {
                    return Err(name
                        .span
                        .issue(Code::PRIVATE, format!("'{}' is private", symbol.id))
                        .note(symbol.span, "declared here"));
                }
                if let Some(refs) = &mut refs {
                    refs.push(Reference {
                        from: format!("{}.{}", source.package, source.module),
                        to: symbol.id.clone(),
                        kind: "import",
                        span: name.span,
                    });
                }
                if let Some(prev) = scope.insert(name.text.clone(), symbol.clone()) {
                    return Err(duplicate(name, prev.span));
                }
            }
            Scope::new(scope, refs.as_deref_mut())?.module(source, &mut unit)?;
            public.append(&mut unit.public);
            module.deep |= unit.module.deep;
            module.constants.append(&mut unit.module.constants);
            module.records.append(&mut unit.module.records);
            module.enums.append(&mut unit.module.enums);
            module.effects.append(&mut unit.module.effects);
            if source.package == self.name && source.module == "main" {
                module.entry = unit
                    .module
                    .entry
                    .map(|index| module.functions.len() + index);
            }
            module.functions.append(&mut unit.module.functions);
        }
        Ok(Linked { module, public })
    }

    pub(super) fn lower(&self, linked: &Linked, last_use: bool) -> Result<ir::Module> {
        self.validate(linked, check::lower(&linked.module)?, last_use)
    }

    pub(super) fn validate(
        &self,
        linked: &Linked,
        mut checked: ir::Module,
        last_use: bool,
    ) -> Result<ir::Module> {
        // Methods are selected by the receiver's resolved nominal type.
        for caller in &mut checked.functions {
            let mut error = None;
            for expr in &mut caller.body {
                expr.visit_mut(&mut |e| {
                    if let ir::Kind::Call {
                        target: ir::Target::Function(index),
                        ..
                    } = e.kind
                    {
                        let Some(f) = linked.module.functions.get(index) else {
                            return;
                        };
                        if f.owner.is_some()
                            && !linked.public.contains(&f.name.span.start)
                            && self.locate(e.span).0.base != self.locate(f.name.span).0.base
                            && error.is_none()
                        {
                            error = Some(
                                e.span
                                    .issue(
                                        Code::PRIVATE,
                                        format!("method '{}' is private", f.name.text),
                                    )
                                    .note(f.name.span, "declared here"),
                            );
                        }
                    }
                });
            }
            if let Some(e) = error {
                return Err(e);
            }
        }
        ownership::validate(&mut checked, last_use)?;
        Ok(checked)
    }
}
