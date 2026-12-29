//! Plan edits against one revision and verify repairs before writing.
use super::{
    Lock, Problem, Project, Result,
    files::{self, Change},
    input,
};
use crate::{emit_checked, format, parser};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditMode {
    Format,
    Safe,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Replacement {
    pub start_byte: usize,
    pub end_byte: usize,
    pub text: String,
}

#[derive(Serialize)]
pub struct Edit {
    pub file: PathBuf,
    pub sha256: String,
    pub replacements: Vec<Replacement>,
}

#[derive(PartialEq, Eq)]
struct Evidence {
    contracts: BTreeMap<String, (bool, super::index::Contract)>,
    references: Vec<(String, String, &'static str)>,
    wasm: Vec<u8>,
}

impl Project {
    fn evidence(
        &self,
        index: super::index::Index<'_>,
        program: &crate::ir::Module,
    ) -> Result<Evidence> {
        let contracts = index
            .symbols
            .into_iter()
            .map(|(id, s)| (id, (s.public, s.contract)))
            .collect();
        let mut references: Vec<_> = index
            .incoming
            .into_values()
            .flatten()
            .filter(|r| r.kind != "import")
            .map(|r| (r.from, r.to, r.kind))
            .collect();
        references.sort();
        let wasm = emit_checked(program, false).map_err(|e| self.problem(e))?;
        Ok(Evidence {
            contracts,
            references,
            wasm,
        })
    }

    fn repairs(&self, changes: &mut BTreeMap<usize, Vec<Replacement>>) -> Result<Evidence> {
        let mut markers = vec![];
        let (index, checked) = self.checked_index(Some(&mut markers))?;
        markers.sort_by_key(|at| at.start);
        markers.dedup();
        for at in markers {
            let (file, local) = self.locate(at);
            if file.package != self.name {
                return Err(Problem::input(
                    &file.path,
                    "automatic fixes cannot edit dependencies",
                ));
            }
            if file.text.get(local.start..local.end) != Some("do") {
                return Err(Problem::input(
                    &file.path,
                    "expected the original do marker",
                ));
            }
            let end_byte = file.text.len() - file.text[local.end..].trim_start_matches(' ').len();
            changes.entry(file.base).or_default().push(Replacement {
                start_byte: local.start,
                end_byte,
                text: String::new(),
            });
        }
        for unused in self.unused_imports(&index) {
            let (file, local) = self.locate(unused.span);
            // A use declaration occupies one line. Preserve any trailing comment.
            let start_byte = file.text[..local.start].rfind('\n').map_or(0, |i| i + 1);
            let end_byte = file.text[local.end..]
                .find(['#', '\n'])
                .map_or(file.text.len(), |i| {
                    let end = local.end + i;
                    end + usize::from(file.text.as_bytes()[end] == b'\n')
                });
            changes.entry(file.base).or_default().push(Replacement {
                start_byte,
                end_byte,
                text: String::new(),
            });
        }
        self.evidence(index, &checked.program)
    }
}

/// With preview enabled this returns the complete edit set without writing
/// files. Positions refer to the original revision. Apply in reverse order.
pub fn edit(path: &Path, mode: EditMode, preview: bool) -> Result<Vec<Edit>> {
    let mut project = input(path, Lock::Read)?;
    let mut planned = BTreeMap::new();
    let before = if mode == EditMode::Safe {
        Some(project.repairs(&mut planned)?)
    } else {
        None
    };
    let mut originals = BTreeMap::new();
    let mut edits = vec![];
    for (index, file) in project.sources.iter_mut().enumerate() {
        if file.package != project.name {
            continue;
        }
        let mut replacements = planned.remove(&file.base).unwrap_or_default();
        replacements.sort_by_key(|r| r.start_byte);
        let mut text = file.text.clone();
        for r in replacements.iter().rev() {
            text.replace_range(r.start_byte..r.end_byte, &r.text);
        }
        let fail = |e: crate::Diagnostic| {
            let name = file.path.to_string_lossy();
            Problem {
                rendered: e.render(&name, &text),
                diagnostic: e.json(&name),
            }
        };
        if mode == EditMode::Format {
            parser::parse_at(&text, 0, !project.packages.is_empty()).map_err(fail)?;
        }
        let pretty = format::format(&text).map_err(fail)?;
        if pretty != text {
            text = pretty;
            replacements = vec![Replacement {
                start_byte: 0,
                end_byte: file.text.len(),
                text: text.clone(),
            }];
        }
        if replacements.is_empty() {
            continue;
        }
        edits.push(Edit {
            file: file.path.clone(),
            sha256: format!("{:x}", Sha256::digest(file.text.as_bytes())),
            replacements,
        });
        originals.insert(index, std::mem::replace(&mut file.text, text));
    }
    if edits.is_empty() {
        return Ok(edits);
    }
    if let Some(before) = before {
        project.rebase();
        let (index, checked) = project.checked_index(None)?;
        if project.evidence(index, &checked.program)? != before {
            return Err(Problem::input(
                path,
                "repair would change resolution, contracts or the generated program",
            ));
        }
    }
    if !preview {
        // An unchanged module may define the contract that justified a fix.
        // Check membership, resolution and all original input bytes again.
        let fresh = input(path, Lock::Read)?;
        if fresh.packages != project.packages || !fresh.files().eq(project.files()) {
            return Err(Problem::input(
                path,
                "project inputs changed during editing",
            ));
        }
        let changes = project
            .sources
            .iter()
            .enumerate()
            .map(|(i, file)| Change {
                path: &file.path,
                original: Some(originals.get(&i).unwrap_or(&file.text)),
                text: &file.text,
            })
            .collect::<Vec<_>>();
        files::apply(&changes)?;
    }
    Ok(edits)
}
