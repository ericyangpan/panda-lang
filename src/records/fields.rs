//! A declaration has a checked layout with distinct opaque parameters.
//! Instantiations get ordinary record layouts and keep the declaring
//! module's field visibility, mutability, defaults and construction rights.
use super::*;

impl<'a> Types<'a> {
    pub(super) fn declare_records(&mut self) -> Result<()> {
        for (id, decl) in self.source.records.iter().enumerate() {
            let mut sub = HashMap::new();
            for name in &decl.generics {
                let key = &name.text;
                if self.named(key).is_some()
                    || self.variants.contains_key(key)
                    || self.generic_ids.contains_key(key)
                    || self.constants.contains_key(key)
                {
                    return Err(name
                        .span
                        .issue(Code::DUPLICATE, "type parameter shadows a declaration"));
                }
                let parameter = Type::Parameter(self.parameters.len());
                self.parameters.push(key.clone());
                sub.insert(key.clone(), parameter);
            }
            self.records[id].fields = self.fields(id, decl, &sub)?;
        }
        Ok(())
    }

    pub fn record_template(&self, name: &str) -> Option<usize> {
        let Type::Record(id) = self.named(name)? else {
            return None;
        };
        let decl = self.source.records.get(id)?;
        (!decl.generics.is_empty()).then_some(id)
    }

    pub fn record_decl(&self, id: usize) -> &'a ast::Record {
        let index = self.record_args.get(&id).map_or(id, |(i, _)| *i);
        &self.source.records[index]
    }

    pub fn apply_record(&mut self, template: usize, args: Vec<Type>, at: Span) -> Result<usize> {
        let decl = &self.source.records[template];
        if decl.generics.len() != args.len() {
            return Err(at.issue(
                Code::ARITY,
                format!(
                    "'{}' requires {} type argument(s), found {}",
                    decl.name.text,
                    decl.generics.len(),
                    args.len()
                ),
            ));
        }
        if args.is_empty() {
            return Ok(template);
        }
        if let Some(&id) = self.record_ids.get(&(template, args.clone())) {
            return Ok(id);
        }
        if self.open_records.len() >= 64 || self.open_records.contains(&template) {
            return Err(at.issue(
                Code::TYPE,
                "recursive generic record or record nesting limit exceeded",
            ));
        }
        if args
            .iter()
            .any(|t| t.view() || t.exclusive() || matches!(t, Type::Outcome(_) | Type::Errors(_)))
        {
            return Err(at.issue(
                Code::ESCAPE,
                "generic record arguments must be ordinary storable values",
            ));
        }
        let parts = args.iter().map(|&t| self.label(t)).collect::<Vec<_>>();
        let name = format!("{}[{}]", decl.name.text, parts.join(", "));
        if self.record_ids.len() >= 4096 || name.len() > 16384 {
            return Err(at.issue(Code::LIMIT, "record specialization limit exceeded"));
        }
        let sub = decl
            .generics
            .iter()
            .zip(&args)
            .map(|(p, t)| (p.text.clone(), *t))
            .collect();
        let id = self.records.len();
        self.records.push(Record {
            name,
            tagged: false,
            fields: vec![],
            scalars: vec![],
        });
        self.open_records.push(template);
        self.records[id].fields = self.fields(id, decl, &sub)?;
        self.open_records.pop();
        self.record_ids.insert((template, args.clone()), id);
        self.record_args.insert(id, (template, args));
        if self.ready {
            let mut states = vec![State::Pending; self.records.len()];
            self.layout(&mut states, id, 0, at)?;
        }
        Ok(id)
    }

    fn fields(
        &mut self,
        i: usize,
        decl: &ast::Record,
        sub: &HashMap<String, Type>,
    ) -> Result<Vec<Field>> {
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
            let ty = self.substitute(ty, sub)?;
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
                    self.constants.get(&n.text).map(|(_, v)| v.clone())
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
                    value =
                        crate::constant::Constant::Decimal(crate::decimal::Decimal::from_int(n).0);
                }
                let actual = value.literal(expr.span).ty;
                let mut proven = false;
                if let Some(d) = self.domain(ty)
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
                                self.label(ty),
                                self.describe(actual)
                            ),
                        )
                        .note(name.span, "field declared here"));
                }
                self.defaults.insert((i, field_id), value);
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
        Ok(fields)
    }
}
