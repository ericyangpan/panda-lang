//! Resolve nominal value types before checking calls. Every field has a
//! statically known range of scalar slots. Direct and indirect cycles are errors.

use crate::{
    Code, Span, ast,
    diagnostic::Result,
    ir::{Field, Record, Type},
};
use std::collections::HashMap;

pub(crate) struct Types {
    ids: HashMap<String, Type>,
    pub records: Vec<Record>,
}

impl Types {
    pub fn collect(module: &ast::Module) -> Result<Self> {
        let mut ids = HashMap::new();
        for (index, decl) in module.records.iter().enumerate() {
            let name = &decl.name;
            if ids.insert(name.text.clone(), Type::Record(index)).is_some() {
                return Err(name
                    .span
                    .issue(Code::DUPLICATE, format!("duplicate type '{}'", name.text)));
            }
        }
        let mut types = Self {
            ids,
            records: vec![],
        };
        for decl in &module.records {
            let mut names = HashMap::new();
            let mut fields = vec![];
            for (name, ty) in &decl.fields {
                if let Some(prev) = names.insert(&name.text, name.span) {
                    return Err(name
                        .span
                        .issue(Code::DUPLICATE, format!("duplicate field '{}'", name.text))
                        .note(prev, "first field here"));
                }
                fields.push(Field {
                    name: name.text.clone(),
                    ty: types.resolve(ty)?,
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
        Ok(types)
    }

    pub fn resolve(&self, ty: &ast::Type) -> Result<Type> {
        Ok(match ty {
            ast::Type::Int => Type::Int,
            ast::Type::Bool => Type::Bool,
            ast::Type::Unit => Type::Unit,
            ast::Type::ArrayInt => Type::ArrayInt,
            ast::Type::Named(name) => *self.ids.get(&name.text).ok_or_else(|| {
                name.span
                    .issue(Code::UNKNOWN, format!("unknown type '{}'", name.text))
            })?,
        })
    }

    pub fn label(&self, ty: Type) -> &str {
        match ty {
            Type::Int => "Int",
            Type::Bool => "Bool",
            Type::Unit => "Unit",
            Type::ArrayInt => "Array[Int]",
            Type::Record(id) => &self.records[id].name,
        }
    }

    pub fn width(&self, ty: Type) -> usize {
        match ty {
            Type::Record(id) => self.records[id].scalars.len(),
            Type::Unit => 0,
            _ => 1,
        }
    }

    fn layout(&mut self, states: &mut [State], id: usize, depth: usize, at: Span) -> Result<()> {
        match states[id] {
            State::Done => return Ok(()),
            State::Visiting => {
                return Err(at.issue(Code::TYPE, "recursive record requires infinite storage"));
            }
            State::Pending => states[id] = State::Visiting,
        }
        if depth >= 64 {
            return Err(at.issue(Code::TYPE, "record nesting limit exceeded"));
        }
        let mut scalars = vec![];
        for field in 0..self.records[id].fields.len() {
            let member = &mut self.records[id].fields[field];
            member.offset = scalars.len();
            match member.ty {
                Type::Record(child) => {
                    self.layout(states, child, depth + 1, at)?;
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
        states[id] = State::Done;
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum State {
    Pending,
    Visiting,
    Done,
}
