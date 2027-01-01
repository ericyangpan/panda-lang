//! Link examples as consumers of the documented module's public surface.
//! No imports or local implementation names leak out of the source file.
use super::*;

fn short(text: &str) -> &str {
    text.rsplit('.').next().unwrap()
}

/// Add a function header and one indentation level. Map the synthetic
/// prefix and EOF to the fences and every body token to its original line.
fn parse_example(start: Span, lines: &[(Span, &str)], end: Span) -> Result<(ast::Function, bool)> {
    let mut text = String::from("fn test_example()\n");
    let mut offsets = vec![];
    for &(span, content) in lines {
        offsets.push((text.len(), span));
        text.push_str("  ");
        text.push_str(content);
        text.push('\n');
    }
    let mut unit = parser::parse_mapped(&text, false, |span| {
        if span.start == text.len() {
            return end;
        }
        let count = offsets.partition_point(|(i, _)| *i <= span.start);
        if count == 0 {
            return start;
        }
        let (offset, line) = offsets[count - 1];
        let at = |i: usize| (line.start + i.saturating_sub(offset + 2)).min(line.end);
        Span {
            start: at(span.start),
            end: at(span.end),
        }
    })?;
    Ok((unit.module.functions.remove(0), unit.module.deep))
}

impl Project {
    pub(in crate::project) fn add_examples(&self, module: &mut ast::Module) -> Result<bool> {
        if self.packages.is_empty()
            || !self
                .sources
                .iter()
                .any(|s| s.package == self.name && s.text.contains("```panda"))
        {
            return Ok(false);
        }
        self.add_examples_from(module, None)
    }

    pub(in crate::project) fn documented_sites(&self) -> Result<Vec<(Span, String)>> {
        self.example_sites(&self.link()?.module, &mut BTreeMap::new())
    }

    fn example_sites(
        &self,
        module: &ast::Module,
        published: &mut BTreeMap<String, Symbols>,
    ) -> Result<Vec<(Span, String)>> {
        let mut sites = vec![];
        walk_declarations(module, |name, variants, kind| {
            let source = self.locate(name.span).0;
            if source.package != self.name || module.visibility(name.span) != Visibility::Public {
                return Ok(());
            }
            sites.push((name.span, name.text.clone()));
            sites.extend(variants.iter().map(|v| (v.span, v.text.clone())));
            published.entry(source.module_id()).or_default().insert(
                short(&name.text).to_owned(),
                Symbol {
                    id: name.text.clone(),
                    span: name.span,
                    visibility: Visibility::Public,
                    kind,
                    variants: variants
                        .iter()
                        .map(|v| Name {
                            text: short(&v.text).to_owned(),
                            span: v.span,
                        })
                        .collect(),
                },
            );
            Ok(())
        })?;
        for record in &module.records {
            if module.visibility(record.name.span) == Visibility::Public
                && self.locate(record.name.span).0.package == self.name
            {
                for field in &record.fields {
                    if field.visibility == Visibility::Public {
                        sites.push((
                            field.name.span,
                            format!("{}.{}", record.name.text, field.name.text),
                        ));
                    }
                }
            }
        }
        for f in &module.functions {
            if f.owner.is_some()
                && module.visibility(f.name.span) == Visibility::Public
                && self.locate(f.name.span).0.package == self.name
            {
                sites.push((f.name.span, check::key(f)));
            }
        }
        sites.sort_by_key(|(at, _)| at.start);
        Ok(sites)
    }

    pub(in crate::project) fn add_examples_from(
        &self,
        module: &mut ast::Module,
        baseline: Option<Vec<(Span, String)>>,
    ) -> Result<bool> {
        let mut published = BTreeMap::new();
        let sites = self.example_sites(module, &mut published)?;
        let sites = baseline.unwrap_or(sites);
        let mut scopes = BTreeMap::new();
        let original = module.functions.len();
        for (at, id) in sites {
            let source = self.locate(at).0;
            if source.package != self.name {
                continue;
            }
            let lines = source.doc_lines(at);
            let mut number = 0;
            let mut open = None;
            for (index, &(fence, line)) in lines.iter().enumerate() {
                let Some((begin, executable)) = open else {
                    if line.starts_with("```") {
                        open = Some((index, line == "```panda"));
                    }
                    continue;
                };
                if line != "```" {
                    continue;
                }
                open = None;
                if !executable {
                    continue;
                }
                number += 1;
                let start = lines[begin].0;
                let (mut function, deep) = parse_example(start, &lines[begin + 1..index], fence)?;
                function.name.text = format!("{id}#{number}");
                let owner = source.module_id();
                if !scopes.contains_key(&owner) {
                    let symbols = published.remove(&owner).unwrap_or_default();
                    scopes.insert(owner.clone(), Scope::new(symbols, BTreeMap::new(), None)?);
                }
                let scope = scopes.get_mut(&owner).unwrap();
                crate::stack::run(deep, || scope.block(&mut function.body))?;
                // The example's code is inside the source file but outside
                // the package for constructor, method and field access.
                module.origins.insert(start.start, "$examples".into());
                module.origins.insert(fence.end, owner);
                module.deep |= deep;
                module.functions.push(function);
            }
            if let Some((begin, true)) = open {
                return Err(lines[begin]
                    .0
                    .error("unclosed Panda example in API documentation"));
            }
        }
        Ok(module.functions.len() != original)
    }
}
