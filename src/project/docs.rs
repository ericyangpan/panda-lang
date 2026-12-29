//! Read API comments from the same source snapshot as the declaration.
//! Keep source spans separate from semantic contracts and their comparisons.
use super::{Project, Source};
use crate::{
    Span,
    ast::{self, Visibility},
    check,
};
use std::collections::BTreeMap;

#[derive(Default, PartialEq, Eq)]
pub(super) struct Documentation {
    pub text: String,
    pub members: BTreeMap<String, (Visibility, String)>,
}

impl Source {
    /// A contiguous run of full-line ## comments immediately before the
    /// declaration, aligned to its indentation. Strip one conventional space.
    pub(super) fn doc_lines(&self, at: Span) -> Vec<(Span, &str)> {
        let prefix = &self.text[..at.start - self.base];
        let declaration = prefix.rsplit_once('\n').map_or(prefix, |(_, tail)| tail);
        let indent = &declaration[..declaration.len() - declaration.trim_start_matches(' ').len()];
        let mut end = prefix.len() - declaration.len();
        let mut lines = vec![];
        while end > 0 {
            let before = &prefix[..end - 1];
            let start = before.rfind('\n').map_or(0, |i| i + 1);
            let Some(text) = before[start..]
                .strip_prefix(indent)
                .and_then(|s| s.strip_prefix("##"))
            else {
                break;
            };
            let content = text.strip_prefix(' ').unwrap_or(text);
            let offset = self.base + before.len() - content.len();
            let content = content.trim_end();
            lines.push((
                Span {
                    start: offset,
                    end: offset + content.len(),
                },
                content,
            ));
            end = start;
        }
        lines.reverse();
        lines
    }
}

impl Project {
    pub(super) fn documentation_by_name(
        &self,
        module: &ast::Module,
    ) -> BTreeMap<String, Documentation> {
        let text = |span| {
            self.locate(span)
                .0
                .doc_lines(span)
                .into_iter()
                .map(|(_, s)| s)
                .collect::<Vec<_>>()
                .join("\n")
        };
        let mut docs = BTreeMap::new();
        let mut add = |id, span| {
            docs.insert(
                id,
                Documentation {
                    text: text(span),
                    members: BTreeMap::new(),
                },
            )
        };
        for (name, _) in &module.constants {
            add(name.text.clone(), name.span);
        }
        for (name, _) in module
            .effects
            .iter()
            .chain(&module.errors)
            .chain(&module.restrictions)
        {
            add(name.text.clone(), name.span);
        }
        for d in &module.domains {
            add(d.name.text.clone(), d.name.span);
        }
        for view in &module.interfaces {
            add(view.name.text.clone(), view.name.span);
        }
        for imp in &module.implementations {
            add(
                format!("{} as {}", imp.owner.text, imp.interface.text),
                imp.interface.span,
            );
        }
        for f in &module.functions {
            add(check::key(f), f.name.span);
        }
        for record in &module.records {
            let mut doc = Documentation {
                text: text(record.name.span),
                ..Documentation::default()
            };
            for field in &record.fields {
                let detail = text(field.name.span);
                if !detail.is_empty() {
                    doc.members
                        .insert(field.name.text.clone(), (field.visibility, detail));
                }
            }
            docs.insert(record.name.text.clone(), doc);
        }
        for ty in &module.enums {
            let mut doc = Documentation {
                text: text(ty.name.span),
                ..Documentation::default()
            };
            for variant in &ty.variants {
                let detail = text(variant.span);
                if !detail.is_empty() {
                    doc.members.insert(
                        variant.text.rsplit('.').next().unwrap().to_owned(),
                        (Visibility::Public, detail),
                    );
                }
            }
            docs.insert(ty.name.text.clone(), doc);
        }
        for file in &self.sources {
            let Some(bundle) = &file.bundle else {
                continue;
            };
            let prefix = file.module_id() + ".";
            for (id, doc) in docs
                .range_mut(prefix.clone()..)
                .take_while(|(id, _)| id.starts_with(&prefix))
            {
                *doc = bundle.document(id);
            }
        }
        docs
    }
}
