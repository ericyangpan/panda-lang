//! Resolve nominal value types before checking calls. Every field has a
//! statically known range of scalar slots. Direct and indirect cycles are errors.

use crate::{
    Code, Span, ast,
    diagnostic::Result,
    ir::{Enum, Field, Outcome, Record, Ty, Type},
};
use std::collections::HashMap;

pub(crate) const BOUNDS_TAG: i32 = 2;
pub(crate) const BOUNDS_SET: usize = 1;
pub(crate) const INPUT_TAG: i32 = 3;
pub(crate) const INPUT_SET: usize = 2;
const BUILTIN_ERRORS: &[(&str, i32)] = &[
    ("Overflow", 1),
    ("Bounds", BOUNDS_TAG),
    ("InputError", INPUT_TAG),
];

pub(crate) fn builtin_error(name: &str) -> bool {
    BUILTIN_ERRORS.iter().any(|(error, _)| *error == name)
}

pub(crate) struct Types<'a> {
    pub source: &'a ast::Module,
    pub defaults: HashMap<usize, crate::constant::Constant>,
    pub constants: crate::constant::Constants,
    ids: HashMap<String, Type>,
    pub records: Vec<Record>,
    pub enums: Vec<Enum>,
    pub outcomes: Vec<Outcome>,
    pub variants: HashMap<String, (usize, i32)>,
    pub error_sets: Vec<Vec<usize>>,
}

impl<'a> Types<'a> {
    pub fn collect(module: &'a ast::Module) -> Result<Self> {
        let mut ids = HashMap::new();
        for (index, decl) in module.records.iter().enumerate() {
            let name = &decl.name;
            if builtin_error(&name.text)
                || ids.insert(name.text.clone(), Type::Record(index)).is_some()
            {
                return Err(name
                    .span
                    .issue(Code::DUPLICATE, format!("duplicate type '{}'", name.text)));
            }
        }
        // Tag 0 means success. The arithmetic helpers return tag 1 on overflow.
        let mut enums = vec![];
        let mut variants = HashMap::new();
        for &(name, tag) in BUILTIN_ERRORS {
            let id = enums.len();
            ids.insert(name.into(), Type::Enum(id));
            enums.push(Enum {
                name: name.into(),
                variants: vec![(name.into(), tag)],
            });
            variants.insert(name.to_string(), (id, tag));
        }
        for decl in &module.enums {
            let id = enums.len();
            if ids.insert(decl.name.text.clone(), Type::Enum(id)).is_some() {
                return Err(decl.name.span.issue(Code::DUPLICATE, "duplicate type"));
            }
            let mut cases = vec![];
            for variant in &decl.variants {
                let tag = (variants.len() + 1) as i32;
                if variants.insert(variant.text.clone(), (id, tag)).is_some() {
                    return Err(variant.span.issue(
                        Code::DUPLICATE,
                        format!("duplicate variant '{}'", variant.text),
                    ));
                }
                cases.push((variant.text.clone(), tag));
            }
            enums.push(Enum {
                name: decl.name.text.clone(),
                variants: cases,
            });
        }
        let constants = crate::constant::collect(module)?;
        for (name, (span, _)) in &constants {
            if ids.contains_key(name)
                || variants.contains_key(name)
                || module.effects.iter().any(|(n, _)| &n.text == name)
            {
                return Err(span.issue(
                    Code::DUPLICATE,
                    format!("constant '{name}' conflicts with a declaration"),
                ));
            }
        }
        let mut types = Self {
            source: module,
            defaults: HashMap::new(),
            constants,
            ids,
            records: vec![],
            enums,
            outcomes: vec![],
            variants,
            error_sets: (0..BUILTIN_ERRORS.len()).map(|id| vec![id]).collect(),
        };
        for decl in &module.records {
            let mut names = HashMap::new();
            let mut fields = vec![];
            for field in &decl.fields {
                let (name, ty) = (&field.name, &field.ty);
                if let Some(prev) = names.insert(&name.text, name.span) {
                    return Err(name
                        .span
                        .issue(Code::DUPLICATE, format!("duplicate field '{}'", name.text))
                        .note(prev, "first field here"));
                }
                if matches!(ty, ast::Type::ViewInt) {
                    return Err(name
                        .span
                        .issue(Code::ESCAPE, "a borrowed view cannot be stored in a record"));
                }
                if matches!(ty, ast::Type::BufferInt) {
                    return Err(name.span.issue(
                        Code::ESCAPE,
                        "an exclusive Buffer cannot be stored in a record",
                    ));
                }
                let ty = types.resolve(ty)?;
                if let Some(expr) = &field.default {
                    let value = crate::constant::evaluate(expr, &|n| {
                        types.constants.get(&n.text).map(|(_, v)| v.clone())
                    })?;
                    let actual = value.literal(expr.span).ty;
                    if actual != crate::ir::Ty::Value(ty) {
                        return Err(expr
                            .span
                            .issue(
                                Code::TYPE,
                                format!(
                                    "default for '{}' must be {}, found {}",
                                    name.text,
                                    types.label(ty),
                                    types.describe(actual)
                                ),
                            )
                            .note(name.span, "field declared here"));
                    }
                    types.defaults.insert(name.span.start, value);
                } else if decl.init > field.visibility {
                    return Err(name
                        .span
                        .issue(
                            Code::PRIVATE,
                            format!(
                                "hidden field '{}' needs a default for {}init",
                                name.text,
                                decl.init.prefix()
                            ),
                        )
                        .note(decl.name.span, "record declared here"));
                }
                fields.push(Field {
                    name: name.text.clone(),
                    ty,
                    offset: 0,
                });
            }
            types.records.push(Record {
                name: decl.name.text.clone(),
                fields,
                scalars: vec![],
            });
        }
        let mut states = vec![State::Pending; types.records.len()];
        for (i, r) in module.records.iter().enumerate() {
            types.layout(&mut states, i, 0, r.name.span)?;
        }
        // The first result type is shared by all checked arithmetic operators.
        types.outcome(Type::Int, 0);
        Ok(types)
    }

    pub fn named(&self, name: &str) -> Option<Type> {
        self.ids.get(name).copied()
    }

    pub fn resolve(&self, ty: &ast::Type) -> Result<Type> {
        Ok(match ty {
            ast::Type::Result(span, _, _) => {
                return Err(span.issue(Code::TYPE, "Result fields are not supported in records"));
            }
            ast::Type::Infer(span) => {
                return Err(span.issue(Code::TYPE, "expected a type annotation"));
            }
            ast::Type::Int => Type::Int,
            ast::Type::Text => Type::Text,
            ast::Type::Bool => Type::Bool,
            ast::Type::Unit => Type::Unit,
            ast::Type::ArrayInt => Type::ArrayInt,
            ast::Type::BufferInt => Type::BufferInt,
            ast::Type::ViewInt => Type::ViewInt,
            ast::Type::Named(name) => *self.ids.get(&name.text).ok_or_else(|| {
                name.span
                    .issue(Code::UNKNOWN, format!("unknown type '{}'", name.text))
            })?,
        })
    }

    pub fn signature_type(&mut self, ty: &ast::Type) -> Result<Type> {
        if let ast::Type::Result(_, success, errors) = ty {
            let inner = self.signature_type(success)?;
            let set = self
                .errors(errors)?
                .expect("parser requires a failure type");
            return Ok(self.outcome(inner, set));
        }
        self.resolve(ty)
    }

    pub fn outcome(&mut self, success: Type, errors: usize) -> Type {
        if let Some(index) = self
            .outcomes
            .iter()
            .position(|o| o.success == success && o.errors == errors)
        {
            return Type::Outcome(index);
        }
        let name = format!(
            "Result[{}, {}]",
            self.label(success),
            self.describe(Ty::Value(Type::Errors(errors)))
        );
        let mut scalars = match success {
            Type::Record(id) => self.records[id].scalars.clone(),
            Type::Outcome(id) => self.outcomes[id].scalars.clone(),
            Type::Unit => vec![],
            ty => vec![ty],
        };
        scalars.push(Type::Errors(errors));
        let index = self.outcomes.len();
        self.outcomes.push(Outcome {
            name,
            success,
            errors,
            scalars,
        });
        Type::Outcome(index)
    }

    pub fn has_view(&self, ty: Type) -> bool {
        match ty {
            Type::ViewInt => true,
            Type::Outcome(id) => self.outcomes[id].scalars.contains(&Type::ViewInt),
            _ => false,
        }
    }

    pub fn label(&self, ty: Type) -> &str {
        match ty {
            Type::Int => "Int",
            Type::Text => "String",
            Type::Bool => "Bool",
            Type::Unit => "Unit",
            Type::ArrayInt => "Array[Int]",
            Type::BufferInt => "Buffer[Int]",
            Type::ViewInt => "View[Int]",
            Type::Record(id) => &self.source.records[id].name.text,
            Type::Enum(id) => &self.enums[id].name,
            Type::Errors(_) => "error union",
            Type::Outcome(id) => &self.outcomes[id].name,
        }
    }

    pub fn errors(&mut self, names: &[ast::Name]) -> Result<Option<usize>> {
        if names.is_empty() {
            return Ok(None);
        }
        let mut set = vec![];
        for name in names {
            let Some(Type::Enum(id)) = self.ids.get(&name.text) else {
                return Err(name.span.issue(
                    Code::TYPE,
                    format!("expected an error enum, found '{}'", name.text),
                ));
            };
            set.push(*id);
        }
        set.sort_unstable();
        set.dedup();
        if let Some(id) = self.error_sets.iter().position(|s| s == &set) {
            return Ok(Some(id));
        }
        self.error_sets.push(set);
        Ok(Some(self.error_sets.len() - 1))
    }

    pub fn describe(&self, ty: Ty) -> String {
        let errors = |id: usize| {
            self.error_sets[id]
                .iter()
                .map(|&i| self.enums[i].name.as_str())
                .collect::<Vec<_>>()
                .join(" | ")
        };
        match ty {
            Ty::Value(Type::Errors(id)) => errors(id),
            Ty::Value(t) => self.label(t).to_string(),
            Ty::Never => "Never".into(),
        }
    }

    pub fn width(&self, ty: Type) -> usize {
        match ty {
            Type::Record(id) => self.records[id].scalars.len(),
            Type::Outcome(id) => self.outcomes[id].scalars.len(),
            Type::Unit => 0,
            _ => 1,
        }
    }

    fn layout(&mut self, states: &mut [State], id: usize, depth: usize, at: Span) -> Result<usize> {
        match states[id] {
            State::Done(height) => {
                if depth + height > 64 {
                    return Err(at.issue(Code::TYPE, "record nesting limit exceeded"));
                }
                return Ok(height);
            }
            State::Visiting => {
                return Err(at.issue(Code::TYPE, "recursive record requires infinite storage"));
            }
            State::Pending => states[id] = State::Visiting,
        }
        if depth >= 64 {
            return Err(at.issue(Code::TYPE, "record nesting limit exceeded"));
        }
        let mut height = 1;
        let mut scalars = vec![];
        for field in 0..self.records[id].fields.len() {
            let member = &mut self.records[id].fields[field];
            member.offset = scalars.len();
            match member.ty {
                Type::Record(child) => {
                    height = height.max(1 + self.layout(states, child, depth + 1, at)?);
                    scalars.extend_from_slice(&self.records[child].scalars);
                }
                Type::Unit => {}
                scalar => scalars.push(scalar),
            }
            if scalars.len() > 128 {
                return Err(at.issue(Code::TYPE, "record exceeds the 128-scalar layout limit"));
            }
        }
        self.records[id].scalars = scalars;
        states[id] = State::Done(height);
        Ok(height)
    }
}

#[derive(Clone, Copy)]
enum State {
    Pending,
    Visiting,
    // Retain the height so that the limit applies in any declaration order.
    Done(usize),
}
