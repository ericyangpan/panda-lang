//! Resolve transparent names before layout. A nominal declaration keeps
//! an independent identity even when its constraint and storage are shared.
use super::*;
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone)]
pub(crate) struct Domain {
    pub name: String,
    pub nominal: bool,
    pub base: Type,
    pub bounds: Option<(i64, i64)>,
    pub validator: Option<ast::Name>,
    pub invalid: Option<usize>,
}

impl Types<'_> {
    pub fn check_method_owner(&self, owner: &ast::Name) -> Result<()> {
        if self
            .source
            .domains
            .iter()
            .any(|d| !d.nominal && d.name.text == owner.text)
        {
            return Err(owner
                .span
                .issue(Code::TYPE, "a transparent alias cannot own methods"));
        }
        Ok(())
    }

    pub fn domain(&self, ty: Type) -> Option<&Domain> {
        match ty {
            Type::Domain { id, .. } => Some(&self.domains[id]),
            _ => None,
        }
    }

    pub(super) fn interval(
        &mut self,
        at: Span,
        lower: i64,
        upper: i64,
        label: Option<&str>,
    ) -> Result<Type> {
        if lower > upper {
            return Err(at.issue(
                Code::TYPE,
                "empty interval, lower bound exceeds upper bound",
            ));
        }
        let name = label
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Int[{lower}..={upper}]"));
        Ok(self.intern_domain(Domain {
            name,
            base: Type::Int,
            nominal: false,
            bounds: Some((lower, upper)),
            validator: None,
            invalid: None,
        }))
    }

    fn intern_domain(&mut self, mut domain: Domain) -> Type {
        let text = domain.base == Type::Text;
        if !domain.nominal
            && let Some(id) = self.domains.iter().position(|d| {
                !d.nominal
                    && d.base == domain.base
                    && d.bounds == domain.bounds
                    && d.validator.as_ref().map(|v| &v.text)
                        == domain.validator.as_ref().map(|v| &v.text)
            })
        {
            return Type::Domain { id, text };
        }
        if domain.bounds.is_some() || domain.validator.is_some() {
            let error = format!("Invalid[{}]", domain.name);
            let tag = (self.variants.len() + 1) as i32;
            let id = self.enums.len();
            self.enums.push(Enum {
                name: error.clone(),
                variants: vec![(error.clone(), tag)],
            });
            self.variants.insert(error.clone(), (id, tag));
            self.ids.insert(error, Type::Enum(id));
            domain.invalid = Some(id);
        }
        let id = self.domains.len();
        let ty = Type::Domain { id, text };
        // The codec generator can call the same checked constructor as
        // a named interval. Brackets cannot occur in a user identifier.
        if domain.name.starts_with("Int[") {
            self.ids.insert(domain.name.clone(), ty);
        }
        self.domains.push(domain);
        ty
    }

    fn domain_type(&mut self, decl: &ast::Domain) -> Result<Type> {
        let name = &decl.name.text;
        let base = match &decl.base {
            ast::Type::Interval(at, lower, upper) if decl.validator.is_none() => {
                if !decl.nominal {
                    return self.interval(*at, *lower, *upper, Some(name));
                }
                if lower > upper {
                    return Err(at.issue(
                        Code::TYPE,
                        "empty interval, lower bound exceeds upper bound",
                    ));
                }
                return Ok(self.intern_domain(Domain {
                    name: name.clone(),
                    base: Type::Int,
                    nominal: true,
                    bounds: Some((*lower, *upper)),
                    validator: None,
                    invalid: None,
                }));
            }
            ty => self.resolve(ty)?,
        };
        if !decl.nominal && decl.validator.is_none() {
            return Ok(base);
        }
        let mut validator = decl.validator.clone();
        let mut bounds = None;
        let representation = if let Some(inner) = self.domain(base) {
            if inner.nominal || validator.is_some() {
                return Err(decl
                    .name
                    .span
                    .issue(Code::TYPE, "expected one base domain and one constraint"));
            }
            validator = inner.validator.clone();
            bounds = inner.bounds;
            inner.base
        } else {
            base
        };
        if !matches!(representation, Type::Int | Type::Text) {
            return Err(decl
                .name
                .span
                .issue(Code::TYPE, "single-value domains require Int or String"));
        }
        Ok(self.intern_domain(Domain {
            name: name.clone(),
            base: representation,
            nominal: decl.nominal,
            bounds,
            validator,
            invalid: None,
        }))
    }

    pub(super) fn declare_domains(&mut self) -> Result<()> {
        let decls = &self.source.domains;
        let mut ids = BTreeMap::new();
        for (i, d) in decls.iter().enumerate() {
            let name = &d.name.text;
            if self.ids.contains_key(name)
                || self.generic_ids.contains_key(name)
                || self.variants.contains_key(name)
                || self.constructors.contains_key(name)
                || self.constants.contains_key(name)
                || ids.insert(name, i).is_some()
            {
                return Err(d
                    .name
                    .span
                    .issue(Code::DUPLICATE, format!("duplicate type '{name}'")));
            }
        }
        for (name, _) in &self.source.effects {
            if ids.contains_key(&name.text) {
                return Err(name
                    .span
                    .issue(Code::DUPLICATE, "effect group conflicts with a type"));
            }
        }
        for f in &self.source.functions {
            if f.owner.is_none() && ids.contains_key(&f.name.text) {
                return Err(f
                    .name
                    .span
                    .issue(Code::DUPLICATE, "function conflicts with a type"));
            }
        }
        let mut pending = vec![0; decls.len()];
        let mut dependencies = vec![vec![]; decls.len()];
        let mut ready = VecDeque::new();
        for (i, decl) in decls.iter().enumerate() {
            // Applying a template resolves its fields immediately. A closed
            // alias therefore also depends on names in those field types,
            // even when the alias appears first in the source.
            let mut expanded = std::collections::HashSet::new();
            let mut work = vec![(&decl.base, &[] as &[ast::Name])];
            while let Some((ty, params)) = work.pop() {
                match ty {
                    ast::Type::Applied(name, args) => {
                        work.extend(args.iter().map(|arg| (arg, params)));
                        if !expanded.insert(&name.text) {
                            continue;
                        }
                        if let Some(template) = self.record_template(&name.text) {
                            let record = &self.source.records[template];
                            work.extend(
                                record
                                    .fields
                                    .iter()
                                    .map(|f| (&f.ty, record.generics.as_slice())),
                            );
                        } else if let Some(&template) = self.generic_ids.get(&name.text) {
                            let choice = &self.templates[template];
                            work.extend(
                                choice
                                    .payloads
                                    .iter()
                                    .flatten()
                                    .map(|f| (&f.ty, choice.generics.as_slice())),
                            );
                        }
                    }
                    ast::Type::Named(name) if !params.iter().any(|p| p.text == name.text) => {
                        if let Some(&other) = ids.get(&name.text) {
                            dependencies[other].push(i);
                            pending[i] += 1;
                        }
                    }
                    _ => {}
                }
            }
            if pending[i] == 0 {
                ready.push_back(i);
            }
        }
        while let Some(i) = ready.pop_front() {
            let d = &decls[i];
            // Aliases of static-only interfaces have no value representation.
            if !self.source.bound_only.contains(&d.name.text) {
                let ty = self.domain_type(d)?;
                self.ids.insert(d.name.text.clone(), ty);
                if let Some(invalid) = self.domain(ty).and_then(|d| d.invalid) {
                    self.ids
                        .insert(format!("Invalid[{}]", d.name.text), Type::Enum(invalid));
                }
            }
            for &j in &dependencies[i] {
                pending[j] -= 1;
                if pending[j] == 0 {
                    ready.push_back(j);
                }
            }
        }
        if let Some(i) = pending.iter().position(|&n| n > 0) {
            return Err(decls[i]
                .name
                .span
                .issue(Code::TYPE, "cyclic type alias or representation"));
        }
        Ok(())
    }
}
