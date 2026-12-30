//! Resolve nominal value types before checking calls. Every field has a
//! statically known range of scalar slots. Direct and indirect cycles are errors.

use crate::{
    Code, Span, ast,
    diagnostic::Result,
    ir::{Enum, Field, Outcome, Record, Ty, Type},
};
use std::collections::HashMap;

mod choices;
mod domains;
mod maps;
pub(crate) use choices::Choice;
pub(crate) use domains::Domain;

pub(crate) const OPTION: usize = 0;
pub(crate) const BOUNDS_TAG: i32 = 2;
pub(crate) const BOUNDS_SET: usize = 1;
pub(crate) const INPUT_TAG: i32 = 3;
pub(crate) const INPUT_SET: usize = 2;
pub(crate) const FILE_TAG: i32 = 8;
pub(crate) const NETWORK_TAG: i32 = 9;
pub(crate) const BUILTIN_ERRORS: &[(&str, i32)] = &[
    ("Overflow", crate::numbers::OVERFLOW),
    ("Bounds", BOUNDS_TAG),
    ("InputError", INPUT_TAG),
    ("DivisionByZero", crate::numbers::DIVISION_BY_ZERO),
    ("InexactDivision", crate::numbers::INEXACT_DIVISION),
    ("PrecisionLoss", crate::numbers::PRECISION_LOSS),
    ("NonFinite", crate::numbers::NONFINITE),
    ("std.fs.FileError", FILE_TAG),
    ("std.net.NetworkError", NETWORK_TAG),
    ("std.json.DecodeError", crate::json::DECODE),
    ("std.json.EncodeError", crate::json::ENCODE),
    ("std.text.TextError", crate::standard::TEXT_ERROR),
    ("std.env.EnvError", crate::standard::ENV_ERROR),
    ("std.time.ClockError", crate::standard::CLOCK_ERROR),
    ("std.path.PathError", crate::standard::PATH_ERROR),
    ("NativeError", crate::standard::NATIVE_ERROR),
    ("std.http.HttpError", crate::standard::HTTP_ERROR),
];

pub(crate) fn builtin_error(name: &str) -> bool {
    BUILTIN_ERRORS.iter().any(|(error, _)| *error == name)
}

pub(crate) struct Types<'a> {
    pub source: &'a ast::Module,
    pub aliases: crate::effects::Aliases<'a>,
    pub parameters: Vec<String>,
    pub bounds: std::collections::BTreeMap<usize, String>,
    pub associated: HashMap<(Type, String), HashMap<String, Type>>,
    pub associated_effects: HashMap<(Type, String), HashMap<String, crate::effects::Effects>>,
    /// Declaration identity is independent of shared or generated source ranges.
    pub defaults: HashMap<(usize, usize), crate::constant::Constant>,
    pub constants: crate::constant::Constants,
    ids: HashMap<String, Type>,
    pub records: Vec<Record>,
    pub elements: Vec<Type>,
    pub maps: HashMap<usize, (Type, Type, Span)>,
    map_ids: HashMap<(Type, Type), usize>,
    array_names: Vec<String>,
    pub enums: Vec<Enum>,
    pub outcomes: Vec<Outcome>,
    pub variants: HashMap<String, (usize, i32)>,
    pub error_sets: Vec<Vec<usize>>,
    groups: crate::sets::Sets,
    pub domains: Vec<Domain>,
    pub choices: HashMap<usize, Choice>,
    pub constructors: HashMap<String, (usize, usize)>,
    pub templates: Vec<ast::Enum>,
    generic_ids: HashMap<String, usize>,
    instances: HashMap<(usize, Vec<Type>), usize>,
    building: Vec<usize>,
    ready: bool,
}

impl<'a> Types<'a> {
    pub fn collect(module: &'a ast::Module) -> Result<Self> {
        let mut ids = HashMap::new();
        if module
            .interfaces
            .iter()
            .any(|i| i.name.text == crate::derive::ENCODABLE)
        {
            ids.extend(
                crate::derive::BUILTIN_CODECS
                    .iter()
                    .map(|&(n, t)| (n.to_owned(), t)),
            );
        }
        if module
            .interfaces
            .iter()
            .any(|i| i.name.text == "std.collections.Ordered")
        {
            for (key, ty) in [
                ("Int", Type::Int),
                ("String", Type::Text),
                ("Decimal", Type::Decimal),
            ] {
                ids.insert(key.into(), ty);
            }
        }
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
        let mut templates = vec![choices::option()];
        templates.extend(crate::check::interfaces::layouts(module)?);
        for decl in &module.enums {
            if !decl.generics.is_empty() || decl.payloads.iter().any(|f| !f.is_empty()) {
                templates.push(decl.clone());
                continue;
            }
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
        let mut constructors = HashMap::new();
        let mut generic_ids = HashMap::new();
        for (i, decl) in templates.iter().enumerate() {
            if ids.contains_key(&decl.name.text)
                || generic_ids.insert(decl.name.text.clone(), i).is_some()
            {
                return Err(decl.name.span.issue(Code::DUPLICATE, "duplicate type"));
            }
            for (j, v) in decl.variants.iter().enumerate() {
                if variants.contains_key(&v.text)
                    || ids.contains_key(&v.text)
                    || constructors.insert(v.text.clone(), (i, j)).is_some()
                {
                    return Err(v
                        .span
                        .issue(Code::DUPLICATE, format!("duplicate variant '{}'", v.text)));
                }
            }
        }
        let constants = crate::constant::collect(module)?;
        for (name, (span, _)) in &constants {
            if ids.contains_key(name)
                || variants.contains_key(name)
                || constructors.contains_key(name)
                || generic_ids.contains_key(name)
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
            aliases: crate::effects::Aliases::collect(module)?,
            domains: vec![],
            groups: crate::sets::Sets::collect("error", &module.errors)?,
            parameters: vec![],
            elements: vec![],
            maps: HashMap::new(),
            map_ids: HashMap::new(),
            array_names: vec![],
            bounds: Default::default(),
            associated: Default::default(),
            associated_effects: Default::default(),
            defaults: HashMap::new(),
            constants,
            ids,
            records: module
                .records
                .iter()
                .map(|r| Record {
                    name: r.name.text.clone(),
                    tagged: false,
                    fields: vec![],
                    scalars: vec![],
                })
                .collect(),
            templates,
            constructors,
            generic_ids,
            instances: HashMap::new(),
            building: vec![],
            ready: false,
            choices: HashMap::new(),
            enums,
            outcomes: vec![],
            variants,
            error_sets: (0..BUILTIN_ERRORS.len()).map(|id| vec![id]).collect(),
        };
        types.declare_domains()?;
        for (group, members) in &module.errors {
            if types.ids.contains_key(&group.text)
                || types.generic_ids.contains_key(&group.text)
                || module.effects.iter().any(|(n, _)| n.text == group.text)
                || types.constants.contains_key(&group.text)
                || module
                    .functions
                    .iter()
                    .any(|f| f.owner.is_none() && f.name.text == group.text)
            {
                return Err(group.span.issue(Code::DUPLICATE, "duplicate error group"));
            }
            types.errors(members)?;
        }
        for (i, decl) in module.records.iter().enumerate() {
            let mut names = HashMap::new();
            let mut fields = vec![];
            for (field_id, field) in decl.fields.iter().enumerate() {
                let (name, ty) = (&field.name, &field.ty);
                if let Some(prev) = names.insert(&name.text, name.span) {
                    return Err(name
                        .span
                        .issue(Code::DUPLICATE, format!("duplicate field '{}'", name.text))
                        .note(prev, "first field here"));
                }
                if matches!(ty, ast::Type::ViewInt | ast::Type::ViewByte) {
                    return Err(name
                        .span
                        .issue(Code::ESCAPE, "a borrowed view cannot be stored in a record"));
                }
                if matches!(ty, ast::Type::BufferInt | ast::Type::BufferByte) {
                    return Err(name.span.issue(
                        Code::ESCAPE,
                        "an exclusive Buffer cannot be stored in a record",
                    ));
                }
                let ty = types.resolve(ty)?;
                if ty.view() || ty.exclusive() {
                    return Err(name.span.issue(
                        Code::ESCAPE,
                        "a view or exclusive buffer cannot be stored in a record",
                    ));
                }
                if matches!(ty, Type::Outcome(_)) {
                    return Err(name
                        .span
                        .issue(Code::TYPE, "Result fields are not supported in records"));
                }
                if let Some(expr) = &field.default {
                    let mut value = crate::constant::evaluate(expr, &|n| {
                        types.constants.get(&n.text).map(|(_, v)| v.clone())
                    })?;
                    if ty == Type::Float
                        && let ast::Kind::Int(n) = expr.kind
                    {
                        value = crate::constant::Constant::Float(
                            crate::numbers::exact_float(n)
                                .map_err(|_| {
                                    expr.span.issue(
                                        Code::LITERAL,
                                        "integer literal cannot be represented exactly as Float",
                                    )
                                })?
                                .to_bits(),
                        );
                    }
                    if ty == Type::Decimal
                        && let crate::constant::Constant::Int(n) = value
                    {
                        value = crate::constant::Constant::Decimal(
                            crate::decimal::Decimal::from_int(n).0,
                        );
                    }
                    let actual = value.literal(expr.span).ty;
                    let mut proven = false;
                    if let Some(d) = types.domain(ty)
                        && !d.nominal
                        && let Some((min, max)) = d.bounds
                        && let crate::constant::Constant::Int(n) = value
                    {
                        if n < min || n > max {
                            return Err(expr.span.issue(
                                Code::LITERAL,
                                format!("{n} is outside {}[{min}..={max}]", d.name),
                            ));
                        }
                        proven = true;
                    }
                    if !proven && actual != crate::ir::Ty::Value(ty) {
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
                    types.defaults.insert((i, field_id), value);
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
                    mutable: field.mutable,
                    name: name.text.clone(),
                    ty,
                    offset: 0,
                });
            }
            types.records[i].fields = fields;
        }
        // Check layout and names even for an unused generic declaration.
        for i in 0..types.templates.len() {
            let decl = &types.templates[i];
            let args = vec![Type::Int; decl.generics.len()];
            let span = decl.name.span;
            let concrete = types.instantiate(i, args, span)?;
            if types.templates[i].generics.is_empty() {
                types
                    .ids
                    .insert(types.templates[i].name.text.clone(), concrete);
            }
        }
        let mut states = vec![State::Pending; types.records.len()];
        for i in 0..types.records.len() {
            let at =
                module.records.get(i).map_or_else(
                    || {
                        types.maps.get(&i).map(|m| m.2).unwrap_or_else(|| {
                            types.templates[types.choices[&i].template].name.span
                        })
                    },
                    |r| r.name.span,
                );
            types.layout(&mut states, i, 0, at)?;
        }
        types.ready = true;
        // The first result type is shared by all checked arithmetic operators.
        types.outcome(Type::Int, 0);
        Ok(types)
    }

    pub fn named(&self, name: &str) -> Option<Type> {
        self.ids.get(name).copied()
    }

    pub fn array(&mut self, element: Type, at: Span) -> Result<Type> {
        match element {
            Type::Int => return Ok(Type::ArrayInt),
            Type::Text => return Ok(Type::ArrayText),
            _ if element.view() || element.exclusive() => {
                return Err(at.issue(
                    Code::ESCAPE,
                    "an array cannot own a view or an exclusive buffer",
                ));
            }
            Type::Outcome(_) | Type::Errors(_) => {
                return Err(at.issue(Code::TYPE, "array elements must be ordinary values"));
            }
            _ => {}
        }
        if let Some(index) = self.elements.iter().position(|&t| t == element) {
            return Ok(Type::Array(index));
        }
        let index = self.elements.len();
        let name = format!("Array[{}]", self.label(element));
        if index >= 4096 || name.len() > 16384 {
            return Err(at.issue(Code::LIMIT, "array specialization limit exceeded"));
        }
        self.elements.push(element);
        self.array_names.push(name);
        Ok(Type::Array(index))
    }

    pub fn resolve(&mut self, ty: &ast::Type) -> Result<Type> {
        self.substitute(ty, &HashMap::new())
    }

    pub fn substitute(
        &mut self,
        ty: &ast::Type,
        substitutions: &HashMap<String, Type>,
    ) -> Result<Type> {
        Ok(match ty {
            ast::Type::Applied(name, params) if name.text == "Array" => {
                let [member] = params.as_slice() else {
                    return Err(name
                        .span
                        .issue(Code::ARITY, "Array requires one type argument"));
                };
                let element = self.substitute(member, substitutions)?;
                self.array(element, name.span)?
            }
            ast::Type::Applied(name, params) if name.text == "Map" => {
                let [key, value] = params.as_slice() else {
                    return Err(name
                        .span
                        .issue(Code::ARITY, "Map requires two type arguments"));
                };
                let key = self.substitute(key, substitutions)?;
                let value = self.substitute(value, substitutions)?;
                self.map(key, value, name.span)?
            }
            ast::Type::Applied(name, params) => {
                let Some(&i) = self.generic_ids.get(&name.text) else {
                    return Err(name.span.issue(
                        Code::UNKNOWN,
                        format!("unknown generic type '{}'", name.text),
                    ));
                };
                let args = params
                    .iter()
                    .map(|p| self.substitute(p, substitutions))
                    .collect::<Result<Vec<_>>>()?;
                self.instantiate(i, args, name.span)?
            }
            ast::Type::Named(name) if substitutions.contains_key(&name.text) => {
                let resolved = substitutions[&name.text];
                if matches!(resolved, Type::Errors(_)) {
                    return Err(name
                        .span
                        .issue(Code::TYPE, "an associated error set is not a value type"));
                }
                resolved
            }
            ast::Type::Named(name) if self.generic_ids.contains_key(&name.text) => {
                self.instantiate(self.generic_ids[&name.text], vec![], name.span)?
            }
            ast::Type::Result(span, _, _) => {
                return Err(span.issue(Code::TYPE, "Result fields are not supported in records"));
            }
            ast::Type::Infer(span) => {
                return Err(span.issue(Code::TYPE, "expected a type annotation"));
            }
            ast::Type::Interval(at, lo, hi) => self.interval(*at, *lo, *hi, None)?,
            ast::Type::Int => Type::Int,
            ast::Type::Float => Type::Float,
            ast::Type::Decimal => Type::Decimal,
            ast::Type::Text => Type::Text,
            ast::Type::Bool => Type::Bool,
            ast::Type::Unit => Type::Unit,
            ast::Type::ArrayInt => Type::ArrayInt,
            ast::Type::ArrayText => Type::ArrayText,
            ast::Type::BufferInt => Type::BufferInt,
            ast::Type::ViewInt => Type::ViewInt,
            ast::Type::ViewByte => Type::ViewByte,
            ast::Type::BufferByte => Type::BufferByte,
            ast::Type::Byte(span) => {
                return Err(span.issue(Code::TYPE, "Byte identifies the unit of a Buffer or View"));
            }
            ast::Type::Named(name) => *self.ids.get(&name.text).ok_or_else(|| {
                if let Some(view) = self
                    .source
                    .interfaces
                    .iter()
                    .find(|v| v.name.text == name.text)
                {
                    let reason = if view.type_level {
                        "a type-level interface"
                    } else {
                        "an interface with unbound associated members"
                    };
                    return name.span.issue(
                        Code::TYPE,
                        format!("'{}' is {reason}, use it as a generic bound", name.text),
                    );
                }
                name.span
                    .issue(Code::UNKNOWN, format!("unknown type '{}'", name.text))
            })?,
        })
    }

    pub fn signature_type(&mut self, ty: &ast::Type, sub: &HashMap<String, Type>) -> Result<Type> {
        if let ast::Type::Result(_, success, errors) = ty {
            let inner = self.signature_type(success, sub)?;
            let set = self
                .projected_errors(errors, sub)?
                .expect("parser requires a failure type");
            return Ok(self.outcome(inner, set));
        }
        self.substitute(ty, sub)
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
            Type::Record(id) | Type::Choice(id) => self.records[id].scalars.clone(),
            Type::Outcome(id) => self.outcomes[id].scalars.clone(),
            Type::Unit => vec![],
            Type::Decimal => vec![Type::Int, Type::Int],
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
            Type::Outcome(id) => self.outcomes[id].scalars.iter().any(|t| t.view()),
            _ => ty.view(),
        }
    }

    pub fn label(&self, ty: Type) -> &str {
        match ty {
            Type::Domain { id, .. } => &self.domains[id].name,
            Type::Parameter(i) => &self.parameters[i],
            Type::Int => "Int",
            Type::Float => "Float",
            Type::Decimal => "Decimal",
            Type::Text => "String",
            Type::Bool => "Bool",
            Type::Unit => "Unit",
            Type::ArrayInt => "Array[Int]",
            Type::Array(i) => &self.array_names[i],
            Type::ArrayText => "Array[String]",
            Type::BufferInt => "Buffer[Int]",
            Type::ViewInt => "View[Int]",
            Type::BufferByte => "Buffer[Byte]",
            Type::ViewByte => "View[Byte]",
            Type::Scalars => "String.Scalars",
            Type::Graphemes => "String.Graphemes",
            Type::Record(id) | Type::Choice(id) => &self.records[id].name,
            Type::Enum(id) => &self.enums[id].name,
            Type::Errors(_) => "error union",
            Type::Outcome(id) => &self.outcomes[id].name,
        }
    }

    pub fn errors(&mut self, names: &[ast::Name]) -> Result<Option<usize>> {
        self.projected_errors(names, &HashMap::new())
    }

    pub fn projected_errors(
        &mut self,
        names: &[ast::Name],
        sub: &HashMap<String, Type>,
    ) -> Result<Option<usize>> {
        if names.is_empty() {
            return Ok(None);
        }
        let mut set = vec![];
        for name in self.groups.expand(names) {
            if let Some(Type::Errors(id)) = sub.get(&name.text) {
                set.extend_from_slice(&self.error_sets[*id]);
                continue;
            }
            let Some(Type::Enum(id)) = self.ids.get(&name.text) else {
                return Err(name.span.issue(
                    Code::TYPE,
                    format!("expected an error enum, found '{}'", name.text),
                ));
            };
            set.push(*id);
        }
        Ok(Some(self.intern_errors(set)))
    }

    /// Builtin tags start at one and follow the builtin enum order.
    pub fn numeric_result(&mut self, success: Type, tags: &[i32]) -> Type {
        let set = self.intern_errors(
            tags.iter()
                .map(|&tag| {
                    let id = tag as usize - 1;
                    debug_assert_eq!(BUILTIN_ERRORS[id].1, tag);
                    id
                })
                .collect(),
        );
        self.outcome(success, set)
    }

    pub fn intern_errors(&mut self, mut set: Vec<usize>) -> usize {
        set.sort_unstable();
        set.dedup();
        if let Some(id) = self.error_sets.iter().position(|s| s == &set) {
            return id;
        }
        self.error_sets.push(set);
        self.error_sets.len() - 1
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
            Type::Record(id) | Type::Choice(id) => self.records[id].scalars.len(),
            Type::Outcome(id) => self.outcomes[id].scalars.len(),
            Type::Unit => 0,
            Type::Decimal => 2,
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
                Type::Record(child) | Type::Choice(child) => {
                    height = height.max(1 + self.layout(states, child, depth + 1, at)?);
                    scalars.extend_from_slice(&self.records[child].scalars);
                }
                Type::Unit => {}
                Type::Decimal => scalars.extend([Type::Int, Type::Int]),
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
