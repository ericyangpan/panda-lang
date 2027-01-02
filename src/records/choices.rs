//! Intern concrete enum layouts. The last scalar is the tag. Each case has
//! a disjoint payload range, so inactive references are always null in Wasm.
use super::*;
use ast::{Access, Name, Parameter};

pub(crate) struct Choice {
    pub template: usize,
    pub args: Vec<Type>,
    /// Start of each variant's field range, with a final sentinel.
    pub starts: Vec<usize>,
    /// Only a compiler-internal collection read may use one extra tag.
    temporary: bool,
}

pub(super) fn option() -> ast::Enum {
    let name = |text: &str| Name {
        text: text.into(),
        span: Span { start: 0, end: 0 },
    };
    ast::Enum {
        name: name("Option"),
        generics: vec![name("T")],
        variants: vec![name("Some"), name("None")],
        payloads: vec![
            vec![Parameter {
                label: Some(name("value")),
                label_required: false,
                default: None,
                name: name("value"),
                ty: ast::Type::Named(name("T")),
                access: Access::Value,
            }],
            vec![],
        ],
    }
}

impl Types<'_> {
    pub fn instantiate(&mut self, template: usize, args: Vec<Type>, at: Span) -> Result<Type> {
        self.instantiate_choice(template, args, at, false)
    }

    pub fn read_option(&mut self, item: Type, at: Span, internal: bool) -> Result<Type> {
        self.instantiate_choice(OPTION, vec![item], at, internal)
    }

    fn instantiate_choice(
        &mut self,
        template: usize,
        args: Vec<Type>,
        at: Span,
        internal_read: bool,
    ) -> Result<Type> {
        let decl = &self.templates[template];
        if args.len() != decl.generics.len() {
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
        if let Some(id) = self.instances.get(&(template, args.clone())) {
            // Reusing a specialization must not make a deeper public type valid.
            if !internal_read && self.choices[id].temporary {
                return Err(at.issue(Code::TYPE, "record nesting limit exceeded"));
            }
            return Ok(Type::Choice(*id));
        }
        if self.building.len() >= MAX_LAYOUT_DEPTH || self.building.contains(&template) {
            return Err(at.issue(
                Code::TYPE,
                "recursive enum requires infinite storage or exceeds nesting limit",
            ));
        }
        if self.instances.len() >= 4096 {
            return Err(at.issue(Code::LIMIT, "too many enum specializations"));
        }
        let mut name = decl.name.text.clone();
        if !args.is_empty() {
            name = format!(
                "{name}[{}]",
                args.iter()
                    .map(|&t| self.label(t))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            if name.len() > 16384 {
                return Err(at.issue(Code::LIMIT, "expanded type name is too long"));
            }
        }
        let substitutions = decl
            .generics
            .iter()
            .zip(&args)
            .map(|(p, t)| (p.text.clone(), *t))
            .collect();
        let mut fields = Vec::new();
        let mut starts = Vec::new();
        self.building.push(template);
        for payload in self.templates[template].payloads.clone() {
            starts.push(fields.len());
            for field in payload {
                let issue_span = if template == OPTION {
                    at
                } else {
                    field.name.span
                };
                let ty =
                    self.stored_member(&field.ty, &substitutions, "enum", "payload", issue_span)?;
                if self.has_view(ty) {
                    return Err(issue_span
                        .issue(Code::ESCAPE, "a borrowed view cannot be stored in an enum"));
                }
                if self.has_exclusive(ty) && !(template == OPTION && ty.buffer()) {
                    return Err(issue_span.issue(
                        Code::ESCAPE,
                        "an exclusive Buffer cannot be stored in an enum",
                    ));
                }
                fields.push(Field {
                    mutable: false,
                    name: field.name.text,
                    ty,
                    offset: 0,
                });
            }
        }
        self.building.pop();
        starts.push(fields.len());
        fields.push(Field {
            mutable: false,
            name: "$tag".into(),
            ty: Type::Enum(0),
            offset: 0,
        });
        let id = self.records.len();
        self.records.push(Record {
            name,
            tagged: true,
            fields,
            scalars: vec![],
        });
        let key = (template, args.clone());
        self.choices.insert(
            id,
            Choice {
                template,
                args,
                starts,
                temporary: false,
            },
        );
        if self.ready {
            let mut states = vec![State::Pending; self.records.len()];
            // Reading a row inside a library body must work for every valid
            // element even when the operation exposes no Option to its caller.
            let budget = MAX_LAYOUT_DEPTH + usize::from(internal_read);
            let height = self.layout(&mut states, id, budget, at)?;
            if height > MAX_LAYOUT_DEPTH {
                self.choices.get_mut(&id).unwrap().temporary = true;
            }
        }
        self.instances.insert(key, id);
        Ok(Type::Choice(id))
    }
}
