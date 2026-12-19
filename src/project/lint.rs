//! Advisory checks never edit a public contract. Requiring a capability
//! at a call is determined by the callee's declared upper bound.
use super::{Answer, Project, Result, index::Contract};
use serde_json::json;
use std::{collections::BTreeSet, fmt::Write};

impl Project {
    pub fn lint(&self, deny_warnings: bool) -> Result<(bool, Answer)> {
        let index = self.index(false, false)?;
        let mut warnings = vec![];
        for (id, symbol) in &index.symbols {
            if self.locate(symbol.span).0.package != self.name {
                continue;
            }
            let Contract::Function {
                effects: Some(declared),
                ..
            } = &symbol.contract
            else {
                continue;
            };
            let needs = &index.requirements[id].effects;
            let unused: Vec<_> = declared.difference(needs).map(String::as_str).collect();
            if unused.is_empty() {
                continue;
            }
            let message = format!(
                "'{id}' declares effects not required by its calls: {}",
                unused.join(", ")
            );
            warnings.push((
                symbol.span,
                json!({
                    "code":"W0501","kind":"unused_effect","severity":"warning","message":message,
                    "primary":self.location(symbol.span),"declaredEffects":declared,
                    "requiredEffects":needs,"unusedEffects":unused,
                }),
            ));
        }
        for (id, refs) in &index.incoming {
            let used: BTreeSet<_> = refs
                .iter()
                .filter(|r| r.kind != "import")
                .map(|r| self.locate(r.span).0.base)
                .collect();
            for r in refs.iter().filter(|r| r.kind == "import") {
                let file = self.locate(r.span).0;
                if file.package == self.name && !used.contains(&file.base) {
                    warnings.push((r.span,json!({
                        "code":"W0201","kind":"unused_import","severity":"warning",
                        "message":format!("unused import '{id}'"),"primary":self.location(r.span),
                    })));
                }
            }
        }
        warnings.sort_by_key(|(span, _)| span.start);
        let ok = !deny_warnings || warnings.is_empty();
        let mut text = String::new();
        for (span, w) in &warnings {
            writeln!(
                text,
                "{}: warning[{}]: {}",
                index.describe(*span),
                w["code"].as_str().unwrap(),
                w["message"].as_str().unwrap()
            )
            .unwrap();
        }
        let diagnostics: Vec<_> = warnings.into_iter().map(|(_, d)| d).collect();
        Ok((
            ok,
            Answer {
                text: text.trim_end().into(),
                json: json!({"version":1,"ok":ok,"diagnostics":diagnostics}),
            },
        ))
    }
}
