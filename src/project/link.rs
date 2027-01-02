//! Resolve imports in two passes. Qualified names preserve nominal identity
//! across modules while local variables, fields and methods keep their syntax.
use super::Project;
use crate::{
    Code, Span,
    ast::{self, Kind, Name, Type, Visibility},
    check,
    diagnostic::Result,
    ir, ownership,
    parser::{self, Unit},
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet},
};

pub(super) struct Linked {
    pub module: ast::Module,
    pub unused_modules: Vec<Name>,
    pub qualified_refs: BTreeMap<usize, String>,
    pub interface_refs: BTreeMap<usize, String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Declaration {
    Constant,
    Type,
    Effects,
    Errors,
    Restrictions,
    Function,
}

impl Declaration {
    fn label(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::Type => "type",
            Self::Effects => "effect set",
            Self::Errors => "error set",
            Self::Restrictions => "restriction set",
            Self::Function => "function",
        }
    }
}

#[derive(Clone)]
struct Symbol {
    id: String,
    span: Span,
    visibility: Visibility,
    kind: Declaration,
    variants: Vec<Name>,
}

type Symbols = BTreeMap<String, Symbol>;

impl Symbol {
    fn exposure_error(&self, at: Span, name: &str, public: Visibility) -> crate::Diagnostic {
        let access = if self.visibility == Visibility::Package {
            "package-private"
        } else {
            "private"
        };
        at.issue(
            Code::PRIVATE,
            format!("{}contract exposes {access} type '{name}'", public.prefix()),
        )
        .note(self.span, "declared here")
    }
}

fn check_prelude_name(name: &Name) -> Result<()> {
    let text = name.text.as_str();
    let builtin = if matches!(text, "print" | "read_stdin" | "assert") {
        "built-in function"
    } else if crate::records::builtin_error(text) {
        "built-in error"
    } else if text == "HeapAlloc"
        || text == "FileSystem"
        || crate::effects::CAPABILITIES.contains(&text)
    {
        "built-in contract"
    } else {
        return Ok(());
    };
    Err(name.span.issue(
        Code::DUPLICATE,
        format!("duplicate binding '{text}' conflicts with a {builtin}"),
    ))
}

fn declarations(owner: &str, unit: &Unit) -> Result<Symbols> {
    let mut symbols = Symbols::new();
    let mut declare = |name: &Name, variants: &[Name], kind| -> Result<()> {
        check_prelude_name(name)?;
        let symbol = Symbol {
            id: if owner.is_empty() {
                name.text.clone()
            } else {
                format!("{owner}.{}", name.text)
            },
            span: name.span,
            visibility: unit.module.visibility(name.span),
            kind,
            variants: variants.to_vec(),
        };
        if let Some(prev) = symbols.insert(name.text.clone(), symbol) {
            let message = if kind == prev.kind {
                format!("duplicate {} '{}'", kind.label(), name.text)
            } else {
                format!(
                    "{} '{}' conflicts with an earlier {}",
                    kind.label(),
                    name.text,
                    prev.kind.label()
                )
            };
            return Err(name
                .span
                .issue(Code::DUPLICATE, message)
                .note(prev.span, "first declared here"));
        }
        Ok(())
    };
    walk_declarations(&unit.module, &mut declare)?;
    Ok(symbols)
}

mod examples;
mod exports;
mod interfaces;

/// Standard declarations enter scope only through explicit per-file imports.
fn standard() -> BTreeMap<String, Symbols> {
    use Declaration::*;
    let mut table = BTreeMap::<String, Symbols>::new();
    for item in super::capabilities::CATALOG
        .iter()
        .filter(|i| i.receiver.is_none() && i.name.starts_with("std."))
    {
        let path = item.name;
        let kind = if item.kind == "function" {
            Function
        } else {
            Type
        };
        let (owner, local) = path.rsplit_once('.').unwrap();
        table.entry(owner.to_owned()).or_default().insert(
            local.to_string(),
            Symbol {
                id: path.to_owned(),
                kind,
                visibility: Visibility::Public,
                span: Span { start: 0, end: 0 },
                variants: vec![],
            },
        );
    }
    table
}

fn std_import(unit: &Unit, module: &str, member: Option<&str>) -> Option<Span> {
    unit.imports
        .iter()
        .find(|p| {
            p.len() >= 2
                && p[0].text == "std"
                && p[1].text == module
                && member.is_none_or(|m| p.get(2).is_none_or(|n| n.text == m))
        })
        .map(|p| p[1].span)
}

// Namespace imports expose all public names. Only resolved uses should
// contribute declarations and bodies to the checked program.
#[derive(Default)]
struct Bundles {
    collections: BTreeMap<String, Span>,
    json: Option<Span>,
    value_types: BTreeSet<String>,
}

impl Bundles {
    fn collect(&mut self, scope: &Scope<'_>, unit: &Unit) {
        if scope.uses_json.get() && self.json.is_none() {
            self.json = std_import(unit, "json", None);
        }
        self.value_types.extend(scope.value_types.take());
        for name in scope.used_collections.take() {
            if let Some(at) = std_import(unit, "collections", Some(&name)) {
                self.collections.entry(name).or_insert(at);
            }
        }
    }

    fn resolve(
        &mut self,
        module: &mut ast::Module,
        refs: Option<&mut Vec<Reference>>,
    ) -> Result<BTreeMap<usize, String>> {
        crate::check::collections_sdk(module, std::mem::take(&mut self.collections))?;
        if let Some(anchor) = self.json {
            crate::derive::declare(module, anchor);
        }
        Ok(interfaces::resolve(module, &self.value_types, refs))
    }
}

pub(crate) fn standalone(unit: Unit) -> Result<ast::Module> {
    Ok(script(unit, None)?.module)
}

fn script(mut unit: Unit, mut refs: Option<&mut Vec<Reference>>) -> Result<Linked> {
    let mut unused_modules = vec![];
    let mut qualified_refs = BTreeMap::new();
    let mut bundles = Bundles::default();
    crate::stack::run(unit.module.deep, || {
        let table = if unit.imports.is_empty() {
            BTreeMap::new()
        } else {
            standard()
        };
        let mut symbols = declarations("", &unit)?;
        let mut modules = BTreeMap::<String, Namespace>::new();
        for path in &unit.imports {
            let name = path.last().unwrap();
            check_prelude_name(name)?;
            let id = path
                .iter()
                .map(|n| n.text.as_str())
                .collect::<Vec<_>>()
                .join(".");
            if let Some(first) = symbols.get(&name.text) {
                return Err(duplicate(name, first.span));
            }
            if let Some(first) = modules.get(&name.text) {
                return Err(duplicate(name, first.name.span));
            }
            if let Some(members) = table.get(&id) {
                modules.insert(
                    name.text.clone(),
                    Namespace {
                        name: name.clone(),
                        symbols: members,
                        variant_owners: OnceCell::new(),
                        minimum: Visibility::Public,
                        used: Cell::new(false),
                    },
                );
            } else if let Some(member) = id.rsplit_once('.').and_then(|(m, n)| table.get(m)?.get(n))
            {
                let mut member = member.clone();
                member.span = name.span;
                if let Some(refs) = &mut refs {
                    refs.push(Reference {
                        from: "<file>".into(),
                        to: member.id.clone(),
                        kind: "import",
                        span: name.span,
                    });
                }
                symbols.insert(name.text.clone(), member);
            } else {
                return Err(name
                    .span
                    .issue(Code::IMPORT, format!("unknown standard import '{id}'")));
            }
        }
        let mut scope = Scope::new(symbols, modules, refs.as_deref_mut())?;
        scope.module("", &mut unit)?;
        bundles.collect(&scope, &unit);
        qualified_refs.extend(scope.qualified_refs.into_inner());
        unused_modules.extend(
            scope
                .modules
                .values()
                .filter(|m| !m.used.get())
                .map(|m| m.name.clone()),
        );
        Ok(())
    })?;
    let interface_refs = bundles.resolve(&mut unit.module, refs)?;
    crate::derive::prepare(&mut unit.module, bundles.json)?;
    Ok(Linked {
        module: unit.module,
        interface_refs,
        unused_modules,
        qualified_refs,
    })
}

fn walk_declarations(
    module: &ast::Module,
    mut declare: impl FnMut(&Name, &[Name], Declaration) -> Result<()>,
) -> Result<()> {
    for (name, _) in &module.constants {
        declare(name, &[], Declaration::Constant)?;
    }
    for d in &module.domains {
        declare(&d.name, &[], Declaration::Type)?;
    }
    for record in &module.records {
        declare(&record.name, &[], Declaration::Type)?;
    }
    for interface in &module.interfaces {
        declare(&interface.name, &[], Declaration::Type)?;
    }
    for decl in &module.enums {
        declare(&decl.name, &decl.variants, Declaration::Type)?;
    }
    for (name, _) in &module.restrictions {
        declare(name, &[], Declaration::Restrictions)?;
    }
    for (name, _) in &module.errors {
        declare(name, &[], Declaration::Errors)?;
    }
    for (name, _) in &module.effects {
        declare(name, &[], Declaration::Effects)?;
    }
    for f in &module.functions {
        if f.owner.is_none() {
            declare(&f.name, &[], Declaration::Function)?;
        }
    }
    Ok(())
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

struct Namespace<'a> {
    name: Name,
    symbols: &'a Symbols,
    variant_owners: OnceCell<BTreeMap<&'a str, &'a str>>,
    minimum: Visibility,
    used: Cell<bool>,
}

impl Namespace<'_> {
    fn variant_owner(&self, name: &str) -> Option<&str> {
        if self.symbols.contains_key(name) {
            return None;
        }
        self.variant_owners
            .get_or_init(|| {
                let mut owners = BTreeMap::new();
                for (owner, symbol) in self.symbols {
                    for variant in &symbol.variants {
                        owners.insert(variant.text.as_str(), owner.as_str());
                    }
                }
                owners
            })
            .get(name)
            .copied()
    }
}

fn visible(symbol: &Symbol, minimum: Visibility, at: Span) -> Result<()> {
    if symbol.visibility < minimum {
        let why = if symbol.visibility == Visibility::Package {
            "package-private"
        } else {
            "private"
        };
        return Err(at
            .issue(Code::PRIVATE, format!("'{}' is {why}", symbol.id))
            .note(symbol.span, "declared here"));
    }
    Ok(())
}

struct Variant {
    id: String,
    owner: String,
    span: Span,
}

struct Scope<'a> {
    modules: BTreeMap<String, Namespace<'a>>,
    refs: Option<&'a mut Vec<Reference>>,
    caller: String,
    projections: BTreeSet<String>,
    parameters: BTreeMap<String, Span>,
    uses_json: Cell<bool>,
    value_types: RefCell<BTreeSet<String>>,
    used_collections: RefCell<BTreeSet<String>>,
    qualified_refs: RefCell<BTreeMap<usize, String>>,
    exported_groups: RefCell<Vec<(Name, Visibility)>>,
    symbols: Symbols,
    variants: BTreeMap<String, Variant>,
}

impl<'a> Scope<'a> {
    fn new(
        symbols: Symbols,
        modules: BTreeMap<String, Namespace<'a>>,
        refs: Option<&'a mut Vec<Reference>>,
    ) -> Result<Self> {
        let mut variants = BTreeMap::new();
        for sym in symbols.values() {
            for variant in &sym.variants {
                if let Some(binding) = symbols.get(&variant.text) {
                    return Err(duplicate(variant, binding.span));
                }
                if let Some(module) = modules.get(&variant.text) {
                    return Err(duplicate(variant, module.name.span));
                }
                check_prelude_name(variant)?;
                let canonical = Variant {
                    owner: sym.id.clone(),
                    id: if sym.id.contains('.') {
                        format!("{}.{}", sym.id, variant.text)
                    } else {
                        variant.text.clone()
                    },
                    span: variant.span,
                };
                if let Some(prev) = variants.insert(variant.text.clone(), canonical) {
                    return Err(variant
                        .span
                        .issue(
                            Code::DUPLICATE,
                            format!("duplicate variant '{}'", variant.text),
                        )
                        .note(prev.span, "first declared here"));
                }
            }
        }
        Ok(Self {
            modules,
            symbols,
            variants,
            refs,
            caller: String::new(),
            projections: Default::default(),
            parameters: BTreeMap::new(),
            uses_json: Cell::new(false),
            value_types: RefCell::default(),
            used_collections: RefCell::default(),
            qualified_refs: RefCell::default(),
            exported_groups: RefCell::default(),
        })
    }

    fn member(&self, prefix: &str, name: &str, at: Span) -> Result<&Symbol> {
        let Some(module) = self.modules.get(prefix) else {
            return Err(at.issue(Code::IMPORT, format!("import module '{prefix}' with use")));
        };
        module.used.set(true);
        let Some(symbol) = module.symbols.get(name) else {
            let mut issue = at.issue(Code::IMPORT, format!("unknown member '{prefix}.{name}'"));
            if let Some(symbol) = module.symbols.values().next()
                && let Some((owner, _)) = symbol.id.rsplit_once('.')
                && owner.starts_with("std.")
            {
                issue = issue.field("catalogFilter", owner);
            }
            return Err(issue);
        };
        visible(symbol, module.minimum, at)?;
        // A namespace and a direct import can expose the same declaration.
        // Record which binding was used before both names become canonical.
        if self.refs.is_some() && self.symbols.get(name).is_some_and(|s| s.id == symbol.id) {
            self.qualified_refs
                .borrow_mut()
                .insert(at.start, symbol.id.clone());
        }
        self.standard_use(symbol);
        Ok(symbol)
    }

    // Importing a namespace keeps variant names qualified. Resolve through
    // the owning enum so visibility, lint and navigation agree with a type use.
    fn qualified_variant(
        &mut self,
        prefix: &str,
        member: &str,
        at: Span,
    ) -> Result<Option<String>> {
        let Some(owner) = self
            .modules
            .get(prefix)
            .and_then(|ns| ns.variant_owner(member))
        else {
            return Ok(None);
        };
        let owner = self.member(prefix, owner, at)?.id.clone();
        let id = format!("{owner}.{member}");
        if let Some(refs) = &mut self.refs
            && !self.caller.is_empty()
        {
            refs.push(Reference {
                from: self.caller.clone(),
                to: owner,
                kind: "variant",
                span: at,
            });
        }
        Ok(Some(id))
    }

    fn generic(&self, n: &Name) -> Result<()> {
        self.binding(n)?;
        if let Some(v) = self.variants.get(&n.text) {
            return Err(duplicate(n, v.span));
        }
        Ok(())
    }

    fn binding(&self, name: &Name) -> Result<()> {
        check_prelude_name(name)?;
        if let Some(module) = self.modules.get(&name.text) {
            return Err(duplicate(name, module.name.span));
        }
        if let Some(span) = self.parameters.get(&name.text) {
            return Err(duplicate(name, *span));
        }
        if let Some(symbol) = self.symbols.get(&name.text) {
            return Err(name
                .span
                .issue(
                    Code::DUPLICATE,
                    format!("binding '{}' shadows a visible declaration", name.text),
                )
                .note(symbol.span, "declared here"));
        }
        Ok(())
    }

    fn standard_use(&self, symbol: &Symbol) {
        if symbol.id.starts_with("std.json.") {
            self.uses_json.set(true);
        } else if let Some(name) = symbol.id.strip_prefix("std.collections.") {
            self.used_collections.borrow_mut().insert(name.to_owned());
        }
    }

    fn qualify(&self, name: &mut Name) {
        if let Some(symbol) = self.symbols.get(&name.text) {
            self.standard_use(symbol);
            name.text.clone_from(&symbol.id);
        }
    }

    fn value_name(&mut self, name: &mut Name) {
        if let Some(symbol) = self
            .symbols
            .get(&name.text)
            .filter(|s| s.kind == Declaration::Constant)
        {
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
        if let Some(sym) = self
            .symbols
            .get(&name.text)
            .filter(|s| crate::records::builtin_error(&s.id))
        {
            self.standard_use(sym);
            name.text.clone_from(&sym.id);
        }
        if name.invalid_target().is_some()
            || name.text.starts_with("std.") && crate::records::builtin_error(&name.text)
        {
            if let Some(refs) = &mut self.refs {
                super::index::reference(refs, &self.caller, name, "type");
            }
            return;
        }
        if let Some(case) = self.variants.get(&name.text) {
            name.text.clone_from(&case.id);
            if let Some(refs) = &mut self.refs
                && !self.caller.is_empty()
            {
                refs.push(Reference {
                    from: self.caller.clone(),
                    to: case.owner.clone(),
                    kind: "variant",
                    span: name.span,
                });
            }
        }
    }

    fn type_name(&self, name: &mut Name, public: Visibility) -> Result<()> {
        if name
            .text
            .split_once('.')
            .is_some_and(|(prefix, _)| self.projections.contains(prefix))
        {
            return Ok(());
        }
        if let Some(arg) = name.invalid_target() {
            let mut target = Name {
                text: arg.into(),
                span: name.span,
            };
            self.type_name(&mut target, public)?;
            name.text = format!("Invalid[{}]", target.text);
            return Ok(());
        }
        let symbol = if let Some((prefix, item)) = name.text.split_once('.') {
            Some(self.member(prefix, item, name.span).map_err(|issue| {
                if self.modules.contains_key(prefix) {
                    issue
                } else {
                    super::import_candidate(issue, Some(prefix), item, "type")
                }
            })?)
        } else {
            self.symbols.get(&name.text)
        };
        if let Some(symbol) = symbol {
            self.standard_use(symbol);
            if public > symbol.visibility && symbol.kind != Declaration::Errors {
                return Err(symbol.exposure_error(name.span, &name.text, public));
            }
            name.text.clone_from(&symbol.id);
            if public > symbol.visibility {
                // A group can be defined in a sibling file. Its qualified
                // members are available only after linking all declarations.
                self.exported_groups
                    .borrow_mut()
                    .push((name.clone(), public));
            }
        }
        Ok(())
    }

    fn value_type_name(&self, name: &mut Name, public: Visibility) -> Result<()> {
        self.type_name(name, public)?;
        self.value_types.borrow_mut().insert(name.text.clone());
        Ok(())
    }

    fn ty(&self, ty: &mut Type, public: Visibility) -> Result<()> {
        match ty {
            Type::Named(name) => self.value_type_name(name, public)?,
            Type::Applied(name, args) => {
                self.value_type_name(name, public)?;
                for arg in args {
                    self.ty(arg, public)?
                }
            }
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
            if name
                .text
                .split_once('.')
                .is_some_and(|(prefix, _)| self.projections.contains(prefix))
            {
                continue;
            }
            if let Some((prefix, item)) = name.text.split_once('.')
                && self.modules.contains_key(prefix)
            {
                name.text = self.member(prefix, item, name.span)?.id.clone();
                continue;
            }
            // No implicit import for built-in dotted capabilities.
            if name.text.contains('.')
                && !matches!(name.text.as_str(), "FileSystem.Read" | "FileSystem.Write")
            {
                return Err(name
                    .span
                    .issue(Code::IMPORT, "import an effect alias with use"));
            }
            self.qualify(name);
        }
        Ok(())
    }

    fn module(&mut self, local_id: &str, unit: &mut Unit) -> Result<()> {
        let ast = &mut unit.module;
        for interface in &mut ast.interfaces {
            self.qualify(&mut interface.name);
            self.effects(&mut interface.within)?;
            for member in &mut interface.associated {
                self.generic(&member.name)?;
                if let ast::AssociatedKind::Effects { within, .. } = &mut member.kind {
                    self.effects(within)?;
                }
            }
        }
        for implementation in &mut ast.implementations {
            // The implementation boundary depends on the resolved interface.
            // Qualify names now and check associated exports after linking.
            self.type_name(&mut implementation.owner, Visibility::Private)?;
            self.type_name(&mut implementation.interface, Visibility::Private)?;
            for member in &mut implementation.associated {
                self.generic(&member.name)?;
                match &mut member.kind {
                    ast::AssociatedKind::Alias(Some(ty)) => self.ty(ty, Visibility::Private)?,
                    ast::AssociatedKind::Errors(errors) => {
                        for name in errors {
                            self.type_name(name, Visibility::Private)?;
                        }
                    }
                    ast::AssociatedKind::Effects {
                        value: Some(names), ..
                    } => self.effects(names)?,
                    ast::AssociatedKind::Alias(None)
                    | ast::AssociatedKind::Effects { value: None, .. } => {}
                }
            }
        }
        for (name, expr) in &mut ast.constants {
            self.qualify(name);
            self.caller.clone_from(&name.text);
            self.expr(expr)?;
            self.caller.clear();
        }
        for decl in &mut ast.domains {
            self.qualify(&mut decl.name);
            let scope = ast
                .access
                .get(&decl.name.span.start)
                .copied()
                .unwrap_or_default();
            if !decl.nominal
                && decl.validator.is_none()
                && let Type::Named(base) = &mut decl.base
            {
                // Naming an interface does not request a runtime value.
                self.type_name(base, scope)?;
            } else {
                self.ty(&mut decl.base, scope)?;
            }
            if let Some(predicate) = &mut decl.validator {
                self.type_name(predicate, Visibility::Private)?;
            }
        }
        for record in &mut ast.records {
            self.qualify(&mut record.name);
            self.caller.clone_from(&record.name.text);
            let scope = ast
                .access
                .get(&record.name.span.start)
                .copied()
                .unwrap_or_default();
            for param in &record.generics {
                self.generic(param)?;
                self.parameters.insert(param.text.clone(), param.span);
            }
            for field in &mut record.fields {
                self.ty(&mut field.ty, scope.min(field.visibility))?;
                if let Some(value) = &mut field.default {
                    self.expr(value)?;
                }
            }
            self.parameters.clear();
            self.caller.clear();
        }
        for decl in &mut ast.enums {
            let scope = ast
                .access
                .get(&decl.name.span.start)
                .copied()
                .unwrap_or_default();
            self.qualify(&mut decl.name);
            for param in &decl.generics {
                self.generic(param)?;
            }
            for payload in decl.payloads.iter_mut().flatten() {
                self.ty(&mut payload.ty, scope)?;
            }
            for variant in &mut decl.variants {
                self.variant(variant);
            }
        }
        for (name, members) in &mut ast.restrictions {
            self.qualify(name);
            for member in members {
                self.type_name(member, Visibility::Private)?;
            }
        }
        for (name, members) in &mut ast.errors {
            self.qualify(name);
            let scope = ast
                .access
                .get(&name.span.start)
                .copied()
                .unwrap_or_default();
            for member in members {
                self.type_name(member, scope)?;
            }
        }
        for (name, members) in &mut ast.effects {
            self.qualify(name);
            self.effects(members)?;
        }
        for f in &mut ast.functions {
            if let Some(interface) = &mut f.implementation {
                self.type_name(interface, Visibility::Private)?;
            }
            let public = ast
                .access
                .get(&f.name.span.start)
                .copied()
                .unwrap_or_default();
            if let Some(owner) = &mut f.owner {
                let local = self.symbols.get(&owner.text).is_some_and(|s| {
                    s.id.rsplit_once('.')
                        .map_or(local_id.is_empty(), |(owner, _)| owner == local_id)
                });
                if !local {
                    if local_id.is_empty() && !self.symbols.contains_key(&owner.text) {
                        return Err(owner
                            .span
                            .issue(Code::UNKNOWN, format!("unknown type '{}'", owner.text)));
                    }
                    return Err(owner.span.issue(
                        Code::IMPORT,
                        "extend requires a type declared in this module",
                    ));
                }
                self.type_name(owner, public)?;
            } else {
                self.qualify(&mut f.name);
            }
            for p in &f.generics {
                self.generic(p)?;
                self.parameters.insert(p.text.clone(), p.span);
            }
            for bound in f.bounds.values_mut() {
                self.type_name(bound, public)?;
            }
            if self.refs.is_some() {
                self.caller = check::key(f);
            }
            self.projections = f.bounds.keys().cloned().collect();
            for p in &mut f.params {
                self.binding(&p.name)?;
                self.value_name(&mut p.name);
                self.ty(&mut p.ty, public)?;
                if let Some(default) = &mut p.default {
                    self.expr(default)?;
                }
            }
            self.ty(&mut f.result, public)?;
            for name in &mut f.fails {
                self.type_name(name, public)?;
            }
            self.effects(&mut f.effects)?;
            for bound in &mut f.forbids {
                self.type_name(bound, Visibility::Private)?;
            }
            self.block(&mut f.body)?;
            self.projections.clear();
            self.parameters.clear();
            self.caller.clear();
        }
        Ok(())
    }

    fn block(&mut self, block: &mut ast::Block) -> Result<()> {
        for expr in block {
            self.expr(expr)?;
        }
        Ok(())
    }

    fn pattern(&mut self, p: &mut ast::Pattern) -> Result<()> {
        if let Some((prefix, member)) = p.name.text.split_once('.')
            && let Some(id) = self.qualified_variant(prefix, member, p.name.span)?
        {
            p.name.text = id;
        } else {
            if p.name.invalid_target().is_some() || p.name.text.contains('.') {
                self.type_name(&mut p.name, Visibility::Private)?;
            }
            self.variant(&mut p.name);
        }
        for (_, child) in &mut p.fields {
            if child.binding() && !self.variants.contains_key(&child.name.text) {
                self.binding(&child.name)?;
            }
            self.pattern(child)?;
        }
        Ok(())
    }

    // Function signatures are indexed from their contracts. Local type
    // annotations, explicit type arguments and closure parameters only occur
    // in the body and must count as uses in this file.
    fn local_type(&mut self, t: &mut Type) -> Result<()> {
        self.ty(t, Visibility::Private)?;
        if let Some(refs) = &mut self.refs {
            exports::type_names(t, &mut |name| {
                super::index::reference(refs, &self.caller, name, "type");
            });
        }
        Ok(())
    }

    fn call_reference(&mut self, name: &Name) {
        if let Some(refs) = &mut self.refs
            && (name.text.contains('.') || self.symbols.contains_key(&name.text))
        {
            refs.push(Reference {
                from: self.caller.clone(),
                to: name.text.clone(),
                kind: "call",
                span: name.span,
            });
        }
    }

    fn expr(&mut self, expr: &mut ast::Expr) -> Result<()> {
        match &mut expr.kind {
            Kind::As(value, view) => {
                self.expr(value)?;
                self.value_type_name(view, Visibility::Private)?;
                if let Some(refs) = &mut self.refs {
                    refs.push(Reference {
                        from: self.caller.clone(),
                        to: view.text.clone(),
                        kind: "type",
                        span: view.span,
                    });
                }
            }
            Kind::Field(base, name) if matches!(&base.kind, Kind::Name(n) if self.modules.contains_key(&n.text)) =>
            {
                let Kind::Name(n) = &base.kind else {
                    unreachable!()
                };
                if let Some(id) = self.qualified_variant(&n.text, &name.text, name.span)? {
                    expr.kind = Kind::Name(Name {
                        text: id,
                        span: name.span,
                    });
                    return Ok(());
                }
                let symbol = self.member(&n.text, &name.text, name.span)?;
                let kind = if symbol.kind == Declaration::Type {
                    "type"
                } else {
                    "constant"
                };
                let qualified = Name {
                    text: symbol.id.clone(),
                    span: name.span,
                };
                if matches!(symbol.kind, Declaration::Constant | Declaration::Type)
                    && let Some(refs) = &mut self.refs
                {
                    refs.push(Reference {
                        from: self.caller.clone(),
                        to: qualified.text.clone(),
                        kind,
                        span: name.span,
                    });
                }
                expr.kind = Kind::Name(qualified);
            }
            Kind::Closure { params, body } => {
                for p in params {
                    self.binding(&p.name)?;
                    self.value_name(&mut p.name);
                    // Local parameter types are never exposed by this declaration.
                    self.local_type(&mut p.ty)?;
                    if let Some(default) = &mut p.default {
                        self.expr(default)?;
                    }
                }
                self.block(body)?;
            }
            Kind::Sequence(body) | Kind::Elements(body) => self.block(body)?,
            Kind::Name(n) => self.value_name(n),
            Kind::Call {
                receiver,
                name,
                args,
                type_args,
                ..
            } => {
                for t in type_args {
                    self.local_type(t)?;
                }
                if let Some(r) = receiver.as_ref()
                    && let Kind::Name(n) = &r.kind
                    && self.modules.contains_key(&n.text)
                {
                    if let Some(id) = self.qualified_variant(&n.text, &name.text, name.span)? {
                        name.text = id;
                    } else {
                        name.text = self.member(&n.text, &name.text, name.span)?.id.clone();
                        self.call_reference(name);
                    }
                    *receiver = None;
                } else if let Some(r) = receiver {
                    self.expr(r)?;
                    if let Kind::Name(n) = &mut r.kind
                        && self
                            .symbols
                            .get(&n.text)
                            .is_some_and(|s| s.kind == Declaration::Type)
                    {
                        self.qualify(n);
                        if let Some(refs) = &mut self.refs {
                            refs.push(Reference {
                                from: self.caller.clone(),
                                to: n.text.clone(),
                                kind: "type",
                                span: n.span,
                            });
                        }
                    }
                } else if self.variants.contains_key(&name.text) {
                    self.variant(name);
                } else {
                    self.qualify(name);
                    self.call_reference(name);
                }
                for a in args {
                    self.expr(&mut a.value)?;
                }
            }
            Kind::Field(x, _)
            | Kind::Try(x)
            | Kind::Discard(x)
            | Kind::Fail(x)
            | Kind::Take(x)
            | Kind::Break(Some(x)) => self.expr(x)?,
            Kind::Assign { target, .. } if matches!(&target.kind, Kind::Name(_)) => {
                let Kind::Assign {
                    target,
                    value,
                    annotation,
                    ..
                } = &mut expr.kind
                else {
                    unreachable!()
                };
                if let Some(t) = annotation {
                    self.local_type(t)?;
                }
                if let Kind::Name(n) = &target.kind {
                    self.binding(n)?;
                }
                self.expr(target)?;
                self.expr(value)?;
            }
            Kind::Assign {
                target: left,
                value: right,
                ..
            }
            | Kind::Binary { left, right, .. } => {
                self.expr(left)?;
                self.expr(right)?;
            }
            Kind::Loop {
                control,
                body,
                otherwise,
            } => {
                match control {
                    ast::Loop::For(name, x) => {
                        self.binding(name)?;
                        self.value_name(name);
                        self.expr(x)?;
                    }
                    ast::Loop::While(x) => self.expr(x)?,
                    ast::Loop::Forever => {}
                }
                self.block(body)?;
                self.block(otherwise)?;
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                self.expr(condition)?;
                self.block(then)?;
                self.block(otherwise)?;
            }
            Kind::Switch { value, arms } => {
                self.expr(value)?;
                for (pattern, body) in arms {
                    self.pattern(pattern)?;
                    self.block(body)?;
                }
            }
            Kind::Int(_)
            | Kind::IntLimit(_)
            | Kind::Float(_)
            | Kind::Decimal(_)
            | Kind::Text(_)
            | Kind::Bool(_)
            | Kind::Unit
            | Kind::Array(_)
            | Kind::Continue
            | Kind::Break(None) => {}
        }
        Ok(())
    }
}

impl Project {
    fn missing_sdk_import(
        &self,
        source: &super::Source,
        path: &[Name],
        table: &BTreeMap<String, Symbols>,
    ) -> bool {
        use crate::lexer::{Kind::*, lex};
        let name = match path {
            [name] => name,
            [prefix, name] if prefix.text == "std" => name,
            _ => return false,
        };
        let conflicts = |s: &str| s.eq_ignore_ascii_case(&name.text);
        if source.package != self.name
            || source.bundle.is_some()
            || !super::manifest::is_sdk_package(&name.text)
            || self.packages.keys().any(|p| conflicts(p))
            || self.sources.iter().any(|s| {
                s.package == self.name && s.module.split('.').next().is_some_and(conflicts)
            })
            // A later enum import can expose a bare variant without
            // mentioning its name anywhere in this source.
            || table.values().flat_map(BTreeMap::values)
                .flat_map(|s| &s.variants).any(|v| v.text == name.text)
        {
            return false;
        }
        // Import errors precede binding checks. Suppress advice for any
        // other unqualified occurrence, including a later import or local.
        lex(&source.text).is_ok_and(|tokens| {
            tokens.windows(2).all(|pair| {
                pair[0].kind != Word(&name.text)
                    || source.base + pair[0].span.start == name.span.start
                    || pair[1].kind == Symbol(".")
            })
        })
    }

    pub(super) fn link(&self) -> Result<Linked> {
        self.resolve_names(None, false)
    }

    pub(super) fn resolve_names(
        &self,
        refs: Option<&mut Vec<Reference>>,
        allow_broken_imports: bool,
    ) -> Result<Linked> {
        self.resolve_units(refs, allow_broken_imports, |_, _| true)
    }

    // A review can select declarations before either pass. This preserves the
    // original source coordinates and the normal import and visibility rules.
    pub(super) fn resolve_units(
        &self,
        mut refs: Option<&mut Vec<Reference>>,
        allow_broken_imports: bool,
        mut select: impl FnMut(&super::Source, &mut Unit) -> bool,
    ) -> Result<Linked> {
        if self.packages.is_empty() {
            let source = &self.sources[0];
            let mut unit = parser::parse_at(&source.text, 0, false)?;
            if !select(source, &mut unit) {
                unit.imports.clear();
                unit.module = ast::Module::default();
            }
            return script(unit, refs);
        }
        let mut table = standard();
        let mut units = vec![];
        for source in &self.sources {
            let mut unit = if let Some(bundle) = &source.bundle {
                bundle.unit(source)?
            } else {
                parser::parse_at(&source.text, source.base, true)?
            };
            if !select(source, &mut unit) {
                continue;
            }
            if let Some(id) = unit.module.entry
                && !source.module.is_empty()
            {
                return Err(unit.module.functions[id].name.span.issue(
                    Code::ENTRY,
                    "only the root src/ module of a package can declare an entry",
                ));
            }
            if source.package == "std" {
                return Err(Span {
                    start: source.base,
                    end: source.base,
                }
                .issue(Code::IMPORT, "the package name 'std' is reserved"));
            }
            let module = table.entry(source.module_id()).or_default();
            for (text, symbol) in declarations(&source.module_id(), &unit)? {
                if let Some(first) = module.get(&text) {
                    return Err(duplicate(
                        &Name {
                            text,
                            span: symbol.span,
                        },
                        first.span,
                    ));
                }
                module.insert(text, symbol);
            }
            units.push((source, unit));
        }
        let mut module = ast::Module::default();
        let mut bundles = Bundles::default();
        let mut exported_groups = vec![];
        let mut unused_modules = vec![];
        let mut qualified_refs = BTreeMap::new();
        for (source, mut unit) in units {
            let id = source.module_id();
            let mut symbols = table[&id].clone();
            let mut modules = BTreeMap::<String, Namespace>::new();
            let mut variant_imports = BTreeSet::new();
            for path in &unit.imports {
                let name = path.last().unwrap();
                check_prelude_name(name)?;
                let head = &path[0];
                let spelling = path
                    .iter()
                    .map(|n| n.text.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                let local = format!("{}.{}", source.package, spelling);
                let dependency =
                    head.text == "std" || self.packages[&source.package].depends_on(&head.text);
                let exists = |s: &str| {
                    table.contains_key(s)
                        || s.rsplit_once('.').is_some_and(|(module, item)| {
                            table.get(module).is_some_and(|m| m.contains_key(item))
                        })
                };
                if dependency && exists(&local) && exists(&spelling) {
                    return Err(head.span.issue(
                        Code::IMPORT,
                        format!("ambiguous package and module '{spelling}'"),
                    ));
                }
                let absolute = dependency || head.text == source.package && !exists(&local);
                let full = if absolute { &spelling } else { &local };
                let owner = full.rsplit_once('.');
                let symbol = owner.and_then(|(owner, member)| table.get(owner)?.get(member));
                let namespace = table.get(full);
                if namespace.is_none() && symbol.is_none() {
                    if allow_broken_imports {
                        continue;
                    }
                    if !absolute && self.packages.contains_key(&head.text) {
                        return Err(head.span.issue(
                            Code::IMPORT,
                            format!("'{}' is not a direct dependency", head.text),
                        ));
                    }
                    let mut message = format!("unknown import '{spelling}'");
                    let package = &name.text;
                    if self.missing_sdk_import(source, path, &table)
                        && !exists(&local)
                        && !exists(&format!("{}.{package}", self.name))
                        && !symbols.contains_key(package)
                        && !modules.contains_key(package)
                    {
                        message += &format!(
                            ". For the SDK package, run 'panda pkg add {package} --sdk' in the project root and write 'use {package}'"
                        );
                    }
                    return Err(name.span.issue(Code::IMPORT, message));
                }
                if let Some(prev) = symbols.get(&name.text) {
                    return Err(duplicate(name, prev.span));
                }
                if let Some(prev) = modules.get(&name.text) {
                    return Err(duplicate(name, prev.name.span));
                }
                let boundary = |target: &str| {
                    if dependency {
                        Visibility::Public
                    } else if target == id {
                        Visibility::Private
                    } else {
                        Visibility::Package
                    }
                };
                if let Some(members) = namespace {
                    if let Some(symbol) = symbol {
                        return Err(duplicate(name, symbol.span));
                    }
                    if full != &id {
                        variant_imports.insert(full.clone());
                    }
                    modules.insert(
                        name.text.clone(),
                        Namespace {
                            name: name.clone(),
                            symbols: members,
                            variant_owners: OnceCell::new(),
                            minimum: boundary(full),
                            used: Cell::new(false),
                        },
                    );
                } else if let Some(symbol) = symbol {
                    if !allow_broken_imports {
                        visible(symbol, boundary(owner.unwrap().0), name.span)?;
                    }
                    if let Some(refs) = &mut refs {
                        refs.push(Reference {
                            from: id.clone(),
                            to: symbol.id.clone(),
                            kind: "import",
                            span: name.span,
                        });
                    }
                    if !symbol.variants.is_empty() {
                        variant_imports.insert(full.clone());
                    }
                    symbols.insert(name.text.clone(), symbol.clone());
                }
            }
            module.variant_imports.insert(source.base, variant_imports);
            crate::stack::run(unit.module.deep, || {
                let mut scope = Scope::new(symbols, modules, refs.as_deref_mut())?;
                scope.module(&id, &mut unit)?;
                bundles.collect(&scope, &unit);
                exported_groups.extend(scope.exported_groups.into_inner());
                qualified_refs.extend(scope.qualified_refs.into_inner());
                for namespace in scope.modules.values().filter(|m| !m.used.get()) {
                    unused_modules.push(namespace.name.clone());
                }
                Ok(())
            })?;
            module.origins.insert(source.base, id);
            module.access.append(&mut unit.module.access);
            module.deep |= unit.module.deep;
            module.constants.append(&mut unit.module.constants);
            module.records.append(&mut unit.module.records);
            module.domains.append(&mut unit.module.domains);
            module.enums.append(&mut unit.module.enums);
            module.interfaces.append(&mut unit.module.interfaces);
            module
                .implementations
                .append(&mut unit.module.implementations);
            module.effects.append(&mut unit.module.effects);
            module.errors.append(&mut unit.module.errors);
            module.restrictions.append(&mut unit.module.restrictions);
            if source.package == self.name
                && let Some(index) = unit.module.entry
            {
                module.entry = Some(module.functions.len() + index);
            }
            module.functions.append(&mut unit.module.functions);
        }
        let declared = module.implementations.len();
        let interface_refs = bundles.resolve(&mut module, refs)?;
        crate::stack::run(module.deep, || {
            exports::check(&mut module, &table, declared, exported_groups)
        })?;
        crate::derive::prepare(&mut module, bundles.json)?;
        Ok(Linked {
            module,
            interface_refs,
            unused_modules,
            qualified_refs,
        })
    }

    pub(super) fn lower(&self, linked: &Linked, last_use: bool) -> Result<ir::Module> {
        self.validate(linked, check::lower(&linked.module)?, last_use, None)
    }

    pub(super) fn validate(
        &self,
        linked: &Linked,
        mut checked: ir::Module,
        last_use: bool,
        extra: Option<&mut Vec<crate::Diagnostic>>,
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
                        let index = checked
                            .specializations
                            .get(&index)
                            .copied()
                            .unwrap_or(index);
                        let Some(f) = linked.module.functions.get(index) else {
                            return;
                        };
                        if f.owner.is_some()
                            && f.implementation.is_none()
                            && linked.module.visibility(f.name.span)
                                < linked.module.boundary(e.span, f.name.span)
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
        ownership::validate_all(&mut checked, last_use, extra)?;
        Ok(checked)
    }
}

#[cfg(test)]
mod tests {
    use super::standard;

    #[test]
    fn standard_inventory_matches_the_program_guide() {
        let guide = include_str!("../../docs/language/programs.md");
        let prelude = guide.split_once("## Standard library\n").unwrap().1;
        let (implicit, imports) = prelude.split_once("### Importable modules\n").unwrap();
        for name in crate::effects::CAPABILITIES.iter().copied().chain(
            crate::records::BUILTIN_ERRORS
                .iter()
                .map(|(name, _)| *name)
                .filter(|n| !n.contains('.')),
        ) {
            assert!(
                implicit.contains(&format!("`{name}`")),
                "missing prelude name {name}"
            );
        }

        let expected: Vec<_> = standard()
            .into_iter()
            .map(|(name, members)| {
                let list = members
                    .keys()
                    .map(|m| format!("`{m}`"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("| `{name}` | {list} |")
            })
            .collect();
        let actual: Vec<_> = imports
            .lines()
            .take_while(|line| !line.starts_with("### "))
            .filter(|line| line.starts_with("| `std."))
            .collect();
        assert_eq!(actual, expected);
    }
}
