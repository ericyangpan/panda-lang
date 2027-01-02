//! Specialize the pattern matrix by one discriminant at a time. Each
//! scrutinee is evaluated once. Only the selected payload is projected.
use super::*;
use ast::Pattern;

struct Row<'a> {
    parts: Vec<(&'a Pattern, Place, String)>,
    body: &'a ast::Block,
    at: Span,
}

type Branches<'a> = Vec<(&'a Pattern, Row<'a>)>;

struct Case {
    name: String,
    tag: i32,
    fields: Vec<(Option<Name>, bool, Place)>,
}

fn describe(name: &str) -> &str {
    name.rsplit('.').next().unwrap()
}

fn missing(span: Span, names: Vec<String>) -> crate::Diagnostic {
    span.issue(
        Code::EXHAUSTIVE,
        format!("non-exhaustive match: missing {}", names.join(", ")),
    )
    .with(json!({"missingCases":names}))
}

fn duplicate(span: Span, name: &str) -> crate::Diagnostic {
    span.issue(
        Code::TYPE,
        format!("unexpected or duplicate pattern '{}'", describe(name)),
    )
}

fn unify(types: &Types, first: &mut Option<(Ty, Span)>, branch: &ir::Block) -> Result<()> {
    let ty = tail(branch);
    if ty == Never {
        return Ok(());
    }
    let at = branch.last().unwrap().span;
    let (prev, original) = *first.get_or_insert((ty, at));
    if prev != ty {
        let expected = types.describe(prev);
        let actual = types.describe(ty);
        return Err(at
            .issue(
                Code::TYPE,
                format!("incompatible branch results: {expected} and {actual}"),
            )
            .with(json!({"expected":expected,"actual":actual}))
            .note(original, "first result here"));
    }
    Ok(())
}

fn ignore_payload(ty: Type, span: Span) -> Result<()> {
    if matches!(ty, Outcome(_)) {
        return Err(span.issue(Code::UNHANDLED, "the nested Result must be handled"));
    }
    Ok(())
}

impl Checker<'_, '_> {
    // Exactly the two wildcard arms of a Result match. Keep the receiver
    // intact so ordinary failure write-back and payload drops still apply.
    pub(super) fn result_predicate(
        &self,
        id: usize,
        value: Expr,
        span: Span,
        ok: bool,
    ) -> Result<Expr> {
        ignore_payload(self.types.outcomes[id].success, span)?;
        let branch = |b| vec![Expr::new(span, Value(Bool), Kind::Bool(b))];
        Ok(Expr::new(
            span,
            Value(Bool),
            Kind::Match {
                slot: None,
                error_slot: None,
                value: Box::new(value),
                ok: branch(ok),
                err: branch(!ok),
            },
        ))
    }

    pub(super) fn switch(
        &mut self,
        value: &ast::Expr,
        arms: &[(Pattern, ast::Block)],
        span: Span,
        hint: Option<Type>,
    ) -> Result<Expr> {
        let scrutinee = self.expr(value)?;
        let hint = hint.or_else(|| self.numeric_hint(arms.iter().map(|(_, body)| body)));
        let rows = arms
            .iter()
            .map(|(p, b)| {
                (
                    p,
                    Row {
                        parts: vec![],
                        body: b,
                        at: p.name.span,
                    },
                )
            })
            .collect();
        self.dispatch(scrutinee, rows, span, hint, "$")
    }

    pub(super) fn temporary(&mut self, ty: Type, at: Span) -> Result<Place> {
        self.reserve_slots(self.types.width(ty), at)?;
        let slot = self.locals.len();
        self.locals.push(ty);
        Ok(Place::new(slot, 0, ty))
    }

    fn branch_rows(
        &mut self,
        mut rows: Vec<Row<'_>>,
        span: Span,
        hint: Option<Type>,
    ) -> Result<ir::Block> {
        // A column containing only bindings needs no test. Select a column
        // with disjoint constructors for every remaining row.
        if let Some(index) = (0..rows[0].parts.len()).find(|&i| {
            rows.iter().all(|row| {
                let p = row.parts[i].0;
                !p.binding() && p.name.text != "_"
            })
        }) {
            let (_, place, path) = &rows[0].parts[index];
            let expr = Expr::new(span, Value(place.ty), Kind::Get(*place));
            let path = path.clone();
            let nested = rows
                .into_iter()
                .map(|mut row| {
                    let (p, _, _) = row.parts.remove(index);
                    (p, row)
                })
                .collect();
            return Ok(vec![self.dispatch(expr, nested, span, hint, &path)?]);
        }
        if rows.len() > 1 {
            return Err(rows[1]
                .at
                .issue(Code::TYPE, "duplicate or overlapping payload patterns")
                .note(rows[0].at, "previous pattern here"));
        }
        let row = rows.pop().unwrap();
        self.scopes.enter();
        let mut body = vec![];
        for (p, place, _) in row.parts {
            if p.name.text == "_" {
                ignore_payload(place.ty, p.name.span)?;
                continue;
            }
            let slot = self.declare(&p.name, place.ty, false)?;
            if let Some(&origin) = self.view_sources.get(&place.slot) {
                self.view_sources.insert(slot, origin);
            }
            // Whole result slots and the sole buffer payload of Some each
            // have one binding per arm. Other projections can have siblings.
            let access = if (self.locals[place.slot] == place.ty || place.ty.buffer())
                && !self.types.has_view(place.ty)
            {
                Kind::Move(place)
            } else {
                Kind::Get(place)
            };
            let load = Expr::new(p.name.span, Value(place.ty), access);
            body.push(Expr::new(
                p.name.span,
                Value(Unit),
                Kind::Set(Place::new(slot, 0, place.ty), Box::new(load)),
            ));
        }
        body.extend(self.block_hint(row.body, hint)?);
        self.scopes.leave();
        Ok(body)
    }

    fn overlapping_failures(
        &self,
        set: usize,
        arms: &[(&Pattern, Row<'_>)],
        catch_all: usize,
    ) -> crate::Diagnostic {
        let failures = self.types.error_sets[set]
            .iter()
            .map(|&i| &self.types.enums[i]);
        let names = failures.clone().map(|e| &e.name).collect::<Vec<_>>();
        let pattern = &arms[catch_all].0.name.text;
        let at = arms[catch_all.max(1)].1.at;
        let mut issue = at.issue(Code::TYPE, format!(
            "duplicate or overlapping payload patterns. Err({pattern}) matches every failure. Use one Err arm or match each case separately."
        ))
        .note(arms[0].1.at, "overlapping pattern here")
        .field("failureTypes", json!(names));

        // List alternatives only if all other arms are distinct, known
        // cases and spelling the remaining names requires no import choice.
        let mut cases = failures
            .flat_map(|e| &e.variants)
            .map(|(name, _)| name.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        if arms.iter().enumerate().all(|(i, (p, _))| {
            i == catch_all || p.fields.is_empty() && cases.remove(p.name.text.as_str())
        }) && cases
            .iter()
            .all(|name| !name.contains('.') && name.starts_with(char::is_uppercase))
        {
            let remaining = cases
                .into_iter()
                .map(|name| format!("Err({name})"))
                .collect::<Vec<_>>();
            if remaining.is_empty() {
                issue.message += " All cases already have explicit arms.";
            } else {
                issue.message += &format!(
                    " The explicit arms leave {} unmatched.",
                    remaining.join(", ")
                );
            }
            issue = issue.field("remainingCases", json!(remaining));
        }
        issue
    }

    fn result_rows(
        &mut self,
        value: Expr,
        arms: Branches<'_>,
        span: Span,
        hint: Option<Type>,
        path: &str,
        id: usize,
    ) -> Result<Expr> {
        let outcome = &self.types.outcomes[id];
        let set = outcome.errors;
        let error = match self.types.error_sets[set].as_slice() {
            [id] => Enum(*id),
            _ => Errors(set),
        };
        let success = outcome.success;
        let mut branches = [Vec::new(), Vec::new()];
        for (p, row) in arms {
            let i = match p.name.text.as_str() {
                "Ok" => 0,
                "Err" => 1,
                _ => return Err(duplicate(p.name.span, &p.name.text)),
            };
            let [(label, child)] = p.fields.as_slice() else {
                return Err(p
                    .name
                    .span
                    .issue(Code::ARITY, "a Result pattern requires one payload"));
            };
            if label.is_some() {
                variants::label(
                    variants::result_label(&p.name.text),
                    label.as_ref(),
                    child.name.span,
                )?;
            }
            branches[i].push((child, row));
        }
        let mut slots = [None; 2];
        let mut blocks = [vec![], vec![]];
        let mut first = None;
        for (i, group) in branches.into_iter().enumerate() {
            let ty = [success, error][i];
            let name = ["Ok", "Err"][i];
            if group.is_empty() {
                return Err(missing(span, vec![path.replace('$', name)]));
            }
            if i == 1
                && path == "$"
                && group.len() > 1
                && let Some(index) = group
                    .iter()
                    .position(|(p, _)| p.binding() || p.name.text == "_")
            {
                return Err(self.overlapping_failures(set, &group, index));
            }
            let child_path = path.replace('$', &format!("{name}($)"));
            let mut rows = vec![];
            if group.len() == 1 && group[0].0.name.text == "_" && !matches!(ty, Outcome(_)) {
                rows.push(group.into_iter().next().unwrap().1);
            } else {
                let place = self.temporary(ty, span)?;
                slots[i] = Some(place.slot);
                if self.types.has_view(ty) {
                    self.view_sources.insert(place.slot, self.origin(&value)?);
                }
                for (child, mut row) in group {
                    row.parts.push((child, place, child_path.clone()));
                    rows.push(row);
                }
            }
            blocks[i] = self.branch_rows(rows, span, hint)?;
            unify(self.types, &mut first, &blocks[i])?;
        }
        let [ok, err] = blocks;
        Ok(Expr::new(
            span,
            first.map_or(Never, |x| x.0),
            Kind::Match {
                slot: slots[0],
                error_slot: slots[1],
                value: Box::new(value),
                ok,
                err,
            },
        ))
    }

    fn cases(&mut self, value: Expr, span: Span) -> Result<(Option<Expr>, Expr, Vec<Case>)> {
        let ids = match value.ty {
            Value(Enum(id)) => vec![id],
            Value(Errors(set)) => self.types.error_sets[set].clone(),
            Value(Choice(id)) => {
                let subject = self.temporary(Choice(id), span)?;
                let set = Expr::new(span, Value(Unit), Kind::Set(subject, Box::new(value)));
                let layout = &self.types.records[id];
                let c = &self.types.choices[&id];
                let decl = &self.types.templates[c.template];
                let place = |i: usize| {
                    let field = &layout.fields[i];
                    Place::new(subject.slot, field.offset, field.ty)
                };
                let tag = place(layout.fields.len() - 1);
                let cases = decl
                    .variants
                    .iter()
                    .enumerate()
                    .map(|(i, n)| Case {
                        name: n.text.clone(),
                        tag: i as i32,
                        fields: decl.payloads[i]
                            .iter()
                            .enumerate()
                            .map(|(j, p)| {
                                (p.label.clone(), p.label_required, place(c.starts[i] + j))
                            })
                            .collect(),
                    })
                    .collect();
                return Ok((
                    Some(set),
                    Expr::new(span, Value(tag.ty), Kind::Get(tag)),
                    cases,
                ));
            }
            _ => {
                return Err(span.issue(Code::TYPE, "variant match requires an enum or error union"));
            }
        };
        let cases = ids
            .iter()
            .flat_map(|&i| &self.types.enums[i].variants)
            .map(|(name, tag)| Case {
                name: name.clone(),
                tag: *tag,
                fields: vec![],
            })
            .collect();
        Ok((None, value, cases))
    }

    fn qualified_case(&self, at: Span, name: &str) -> Option<String> {
        let (owner, variant) = name.rsplit_once('.')?;
        let (module, _) = owner.rsplit_once('.')?;
        let (_, imports) = self
            .types
            .source
            .variant_imports
            .range(..=at.start)
            .next_back()?;
        (imports.contains(module) && !imports.contains(owner))
            .then(|| format!("{}.{variant}", describe(module)))
    }

    fn case_spelling(&self, at: Span, name: &str) -> String {
        self.qualified_case(at, name)
            .unwrap_or_else(|| describe(name).to_owned())
    }

    fn dispatch(
        &mut self,
        value: Expr,
        arms: Branches<'_>,
        span: Span,
        hint: Option<Type>,
        path: &str,
    ) -> Result<Expr> {
        if let Value(Outcome(id)) = value.ty {
            return self.result_rows(value, arms, span, hint, path, id);
        }
        if arms
            .iter()
            .any(|(p, _)| matches!(p.name.text.as_str(), "Ok" | "Err"))
        {
            return Err(span.issue(
                Code::PROPAGATION,
                format!(
                    "match on Ok and Err requires a fallible expression, found {}",
                    self.types.describe(value.ty)
                ),
            ));
        }
        self.reserve_slots(1, span)?;
        let (init, subject, cases) = self.cases(value, span)?;
        let mut groups = BTreeMap::<String, Vec<Row>>::new();
        for (p, mut row) in arms {
            let name = match self.types.named(&p.name.text) {
                Some(Enum(id)) if p.name.invalid_target().is_some() => &self.types.enums[id].name,
                _ => &p.name.text,
            };
            let Some(case) = cases.iter().find(|c| c.name == *name) else {
                let mut candidates: Vec<_> = cases
                    .iter()
                    .filter(|c| describe(&c.name) == p.name.text)
                    .filter(|c| !c.fields.is_empty() || !groups.contains_key(&c.name))
                    .filter_map(|c| self.qualified_case(p.name.span, &c.name))
                    .collect();
                if !candidates.is_empty() {
                    candidates.sort();
                    return Err(p
                        .name
                        .span
                        .issue(
                            Code::TYPE,
                            format!(
                                "pattern '{}' needs a module prefix, use {}",
                                p.name.text,
                                candidates.join(" or ")
                            ),
                        )
                        .with(json!({"actual":p.name.text,"qualifiedCases":candidates})));
                }
                return Err(duplicate(p.name.span, &p.name.text));
            };
            if case.fields.len() != p.fields.len() {
                return Err(p.name.span.issue(
                    Code::ARITY,
                    format!("expected {} payload pattern(s)", case.fields.len()),
                ));
            }
            for (i, ((label, child), (expected, required, place))) in
                p.fields.iter().zip(&case.fields).enumerate()
            {
                if *required || label.is_some() {
                    variants::label(
                        expected.as_ref().map_or("_", |n| n.text.as_str()),
                        label.as_ref(),
                        child.name.span,
                    )?;
                }
                let labels = case
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(j, (n, required, _))| {
                        let val = if i == j { "$" } else { "_" };
                        n.as_ref()
                            .filter(|_| *required)
                            .map_or_else(|| val.into(), |n| format!("{}: {val}", n.text))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                row.parts.push((
                    child,
                    *place,
                    path.replace(
                        '$',
                        &format!("{}({labels})", self.case_spelling(span, &case.name)),
                    ),
                ));
            }
            let group = groups.entry(case.name.clone()).or_default();
            if case.fields.is_empty() && !group.is_empty() {
                return Err(duplicate(p.name.span, &case.name));
            }
            group.push(row);
        }
        let mut absent = vec![];
        let mut branches = vec![];
        let mut first = None;
        for case in cases {
            if let Some(rows) = groups.remove(&case.name) {
                let block = self.branch_rows(rows, span, hint)?;
                unify(self.types, &mut first, &block)?;
                branches.push((case.tag, block));
            } else {
                absent.push(path.replace('$', &self.case_spelling(span, &case.name)));
            }
        }
        if !absent.is_empty() {
            absent.sort();
            return Err(missing(span, absent));
        }
        let Some((_, fallback)) = branches.pop() else {
            return Err(span.issue(Code::TYPE, "match requires a nonempty enum"));
        };
        let ty = first.map_or(Never, |x| x.0);
        let switch = Expr::new(
            span,
            ty,
            Kind::Switch {
                value: Box::new(subject),
                arms: branches,
                fallback,
            },
        );
        Ok(if let Some(set) = init {
            Expr::new(span, ty, Kind::Sequence(vec![set, switch]))
        } else {
            switch
        })
    }
}
