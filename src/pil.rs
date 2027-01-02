//! A pass boundary for Panda Intermediate Language. Check the typed tree
//! independently of source name lookup and backend instruction selection.
mod body;
mod calls;
mod snapshot;
use crate::{
    Code, Diagnostic, Span,
    ast::{Access, Op},
    diagnostic::Result,
    ir::{
        self, Block, Expr, Function, Host, Kind, Loop, Module, Place, Target, Ty, Ty::*, Type,
        Type::*,
    },
};
use serde_json::json;
pub use snapshot::{Snapshot, dump, parse, validate};
use std::collections::{BTreeMap, BTreeSet};

// The shared JSON runtime is also compiled into standalone native
// programs, which do not link the compiler's serialization dependencies.
impl serde::Serialize for crate::json::Op {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{self:?}"))
    }
}

const ZERO: Span = Span { start: 0, end: 0 };

#[derive(Clone, Copy)]
struct Check<'a> {
    module: &'a Module,
    pass: &'static str,
}

fn tail(body: &Block) -> Ty {
    body.last().map_or(Value(Unit), |e| e.ty)
}

pub(crate) fn verify(module: &Module, pass: &'static str) -> Result<()> {
    let check = Check { module, pass };
    check.layout()?;
    let mut facts = Facts::default();
    for (id, f) in module.functions.iter().enumerate() {
        check.function(id, f, &mut facts)?;
    }
    if facts.hosts != module.hosts
        || facts.unicode != module.unicode
        || facts.graphemes != module.graphemes
    {
        return Err(check.error(
            ZERO,
            "runtime requirements disagree with the instruction stream",
        ));
    }
    check.costs(facts)?;
    if pass != "lowering" {
        crate::ownership::verify_after(module).map_err(|e| check.error(e.span, &e.message))?;
    }
    Ok(())
}

#[derive(Default)]
struct Facts {
    hosts: BTreeSet<Host>,
    unicode: bool,
    graphemes: bool,
    calls: Vec<Vec<(usize, Span)>>,
    allocations: BTreeMap<usize, Span>,
}

impl Check<'_> {
    fn error(self, span: Span, problem: &str) -> Diagnostic {
        span.issue(
            Code::PIL,
            format!("internal error in {0} PIL: {problem}", self.pass),
        )
        .with(json!({"pass":self.pass}))
    }

    fn valid(self, t: Type) -> bool {
        let m = self.module;
        match t {
            Record(id) | Choice(id) => m
                .records
                .get(id)
                .is_some_and(|r| r.tagged == matches!(t, Choice(_))),
            Outcome(id) => id < m.outcomes.len(),
            Errors(id) => id < m.error_sets.len(),
            Enum(id) => id < m.enums.len(),
            Parameter(id) => id < m.parameters.len(),
            Array(id) => m
                .elements
                .get(id)
                .is_some_and(|t| *t != Text && !t.exclusive()),
            OwnedArray(id) => m.elements.get(id).is_some_and(|t| t.buffer()),
            BufferRows(id) | ViewRows(id) => m.elements.get(id).is_some_and(|t| !t.exclusive()),
            Domain { id, text } => m
                .domains
                .get(id)
                .is_some_and(|d| d.base == if text { Text } else { Int }),
            _ => true,
        }
    }

    fn underlying(self, t: Type) -> Type {
        match t {
            Domain { text: true, .. } => Text,
            Domain { text: false, .. } => Int,
            _ => t,
        }
    }

    fn layout(self) -> Result<()> {
        let m = self.module;
        if m.specializations
            .iter()
            .any(|(&k, &v)| k >= m.functions.len() || v >= k)
            || m.json_layouts.keys().any(|&i| i >= m.records.len())
            || m.variants.keys().any(|&i| i >= m.records.len())
            || m.error_sets.iter().flatten().any(|&i| i >= m.enums.len())
        {
            return Err(self.error(ZERO, "unresolved declaration or type index"));
        }
        for (id, &element) in m.elements.iter().enumerate() {
            if !self.valid(element)
                || matches!(element, OwnedArray(_))
                || matches!(element, Choice(i) if m.records[i].scalars.iter().any(|t| t.exclusive()))
                || element.view()
                || matches!(element, Outcome(_) | Errors(_) | Int)
                || matches!(element, Array(i) | BufferRows(i) if i >= id)
            {
                return Err(self.error(ZERO, "invalid collection element layout"));
            }
        }
        if m.domains.iter().any(|d| {
            !matches!(d.base, Text | Int)
                || d.bounds.is_some_and(|(lo, hi)| d.base != Int || lo > hi)
        }) {
            return Err(self.error(ZERO, "invalid domain or empty interval"));
        }
        for (id, r) in m.records.iter().enumerate() {
            let mut offset = 0;
            for field in &r.fields {
                if field.offset != offset || !self.valid(field.ty) || matches!(field.ty, Outcome(_))
                {
                    return Err(self.error(ZERO, "invalid field type or offset"));
                }
                let lanes = m.scalars(&field.ty);
                if lanes.iter().any(|t| t.exclusive())
                    && !(r.tagged
                        && field.ty.buffer()
                        && m.variants.get(&id).is_some_and(|v| v == &[0, 1, 1])
                        && r.name.starts_with("Option["))
                {
                    return Err(self.error(ZERO, "invalid exclusive payload layout"));
                }
                if r.scalars.get(offset..offset + lanes.len()) != Some(lanes) {
                    return Err(self.error(ZERO, "field does not match its storage"));
                }
                offset += lanes.len();
            }
            if offset != r.scalars.len() || r.tagged != m.variants.contains_key(&id) {
                return Err(self.error(ZERO, "inconsistent record layout"));
            }
            if let Some(starts) = m.variants.get(&id)
                && (starts.first() != Some(&0)
                    || !starts.is_sorted()
                    || starts.last().copied() != r.fields.len().checked_sub(1)
                    || r.fields.last().is_none_or(|f| f.ty != Enum(0)))
            {
                return Err(self.error(ZERO, "invalid tagged payload boundaries"));
            }
        }
        for &id in &m.map_setters {
            if m.library.get(&id) != Some(&"set!")
                || !m.specializations.contains_key(&id)
                || m.functions.get(id).is_none_or(|f| {
                    f.params != [Access::Mut, Access::Value, Access::Value]
                        || f.result != Unit
                        || f.fails
                        || !f.effects.is_empty()
                })
            {
                return Err(self.error(
                    ZERO,
                    "invalid Map.set! target for stores or JSON map decoding",
                ));
            }
        }
        for (&id, layout) in &m.json_layouts {
            let record = &m.records[id];
            if let Some(map) = layout.map {
                let columns = &record.fields;
                if record.tagged
                    || !layout.defaults.is_empty()
                    || columns.len() != 3
                    || columns[0].ty != ArrayText
                    || columns[1].ty.array_element(&m.elements) != Some(map.value)
                    || columns[2].ty != ArrayInt
                    || layout.directions.contains(&ir::JsonDirection::Decode)
                        != map.insert.is_some()
                    || map.insert.is_some_and(|index| {
                        !m.map_setters.contains(&index)
                            || !m.functions[index].locals.starts_with(&[
                                Record(id),
                                Text,
                                map.value,
                            ])
                    })
                {
                    return Err(self.error(ZERO, "invalid JSON map layout or insertion target"));
                }
            }
            if record.tagged && (m.variants[&id] != [0, 1, 1] || !layout.defaults.is_empty())
                || layout.defaults.iter().any(|(&i, value)| {
                    record
                        .fields
                        .get(i)
                        .is_none_or(|field| !self.literal(value, Value(field.ty)))
                })
            {
                return Err(self.error(ZERO, "invalid JSON layout or field default"));
            }
        }
        self.finite_records()?;
        for (i, outcome) in m.outcomes.iter().enumerate() {
            if !self.valid(outcome.success)
                || !self.valid(Errors(outcome.errors))
                || matches!(outcome.success,Outcome(j) if j>=i)
                || outcome.scalars.split_last()
                    != Some((&Errors(outcome.errors), m.scalars(&outcome.success)))
            {
                return Err(self.error(ZERO, "invalid Result lanes or failure set"));
            }
        }
        let mut errors = BTreeMap::new();
        if let Some(i) = m.entry {
            let Some(f) = m.functions.get(i) else {
                return Err(self.error(ZERO, "invalid entry index"));
            };
            if f.result != Unit || !f.params.is_empty() {
                return Err(self.error(ZERO, "entry must have no parameters and return Unit"));
            }
            if let Some(set) = f.failures.and_then(|s| m.error_sets.get(s)) {
                for &e in set {
                    for (name, tag) in &m.enums[e].variants {
                        errors.insert(*tag, name.clone());
                    }
                }
            }
        }
        if errors != m.entry_errors {
            return Err(self.error(ZERO, "entry failure mapping differs from its declaration"));
        }
        for (&i, &(_, at)) in &m.native_calls {
            if !m.functions.get(i).is_some_and(|f| {
                f.locals == [ViewByte, Int]
                    && f.params == [Access::Value, Access::Value]
                    && f.result == BufferByte
                    && f.fails
                    && f.effects.is_empty()
                    && matches!(
                        f.body.as_slice(),
                        [Expr {
                            kind: Kind::Unreachable,
                            ..
                        }]
                    )
            }) {
                return Err(self.error(at, "invalid native binding signature"));
            }
        }
        Ok(())
    }

    fn finite_records(self) -> Result<()> {
        // Topological elimination also detects cycles consisting solely of
        // zero-width members, which lane comparisons cannot distinguish.
        let mut incoming = vec![0usize; self.module.records.len()];
        fn edges(r: &ir::Record) -> impl Iterator<Item = usize> + '_ {
            r.fields.iter().filter_map(|field| match field.ty {
                Record(i) | Choice(i) => Some(i),
                _ => None,
            })
        }
        for r in &self.module.records {
            for i in edges(r) {
                incoming[i] += 1;
            }
        }
        let mut work: Vec<_> = incoming
            .iter()
            .enumerate()
            .filter_map(|(i, &n)| (n == 0).then_some(i))
            .collect();
        let mut seen = 0;
        while let Some(i) = work.pop() {
            seen += 1;
            for j in edges(&self.module.records[i]) {
                incoming[j] -= 1;
                if incoming[j] == 0 {
                    work.push(j);
                }
            }
        }
        if seen != incoming.len() {
            return Err(self.error(ZERO, "recursive value layout"));
        }
        Ok(())
    }

    fn function(self, id: usize, f: &Function, facts: &mut Facts) -> Result<()> {
        let at = f.body.first().map_or(ZERO, |e| e.span);
        if f.params.len() > f.locals.len()
            || !f.locals.iter().all(|t| self.valid(*t))
            || !self.valid(f.result)
            || f.writable
                .iter()
                .any(|&i| i >= f.locals.len() || f.locals[i].view())
            || f.params
                .iter()
                .enumerate()
                .any(|(i, a)| (*a == Access::Mut) != f.writable.contains(&i))
            || f.fails != f.failures.is_some()
            || f.failures.is_some_and(|s| !self.valid(Errors(s)))
            || f.params
                .iter()
                .enumerate()
                .filter_map(|(i, a)| (*a == Access::Mut).then_some(i))
                .ne(f.mutable_params.iter().copied())
        {
            return Err(self.error(
                at,
                "invalid function signature, locals or write-back parameters",
            ));
        }
        if tail(&f.body) != Never && tail(&f.body) != Value(f.result) {
            return Err(self.error(at, "function exit type disagrees with the declared result"));
        }
        for (&view, source) in &f.view_sources {
            if !f
                .locals
                .get(view)
                .is_some_and(|t| self.module.scalars(t).iter().any(|s| s.view()))
                || !self.place(f, *source)
                || source.slot == view
            {
                return Err(self.error(at, "invalid owner of a borrowed view"));
            }
        }
        if self.pass != "lowering" {
            let mut drops = f.drops.iter();
            for (i, t) in f.locals.iter().enumerate() {
                if f.shared_params.contains(&i)
                    || (t.exclusive()
                        && matches!(f.params.get(i), Some(Access::Value | Access::Mut)))
                {
                    continue;
                }
                for (j, &ty) in self.module.scalars(t).iter().enumerate() {
                    if ty.managed() && drops.next() != Some(&Place::new(i, j, ty)) {
                        return Err(self.error(at, "missing or incorrect managed-value cleanup"));
                    }
                }
            }
            if drops.next().is_some() {
                return Err(self.error(at, "unexpected cleanup or release of borrowed storage"));
            }
        }
        facts.calls.push(Vec::new());
        self.body(id, f, facts)
    }

    fn costs(self, facts: Facts) -> Result<()> {
        let mut seen = vec![false; self.module.functions.len()];
        let mut todo: Vec<_> = self
            .module
            .functions
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.no_alloc.then_some(i))
            .collect();
        while let Some(i) = todo.pop() {
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            if let Some(&at) = facts.allocations.get(&i) {
                return Err(self.error(at, "HeapAlloc prohibition invalidated by lowering"));
            }
            for &(callee, at) in &facts.calls[i] {
                let target = &self.module.functions[callee];
                if (target.published && !target.no_alloc)
                    || self.module.native_calls.contains_key(&callee)
                {
                    return Err(self.error(at, "missing HeapAlloc proof at a call boundary"));
                }
                todo.push(callee);
            }
        }
        Ok(())
    }
}
