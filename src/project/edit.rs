//! Plan edits against one revision and verify repairs before writing.
use super::{
    Lock, Problem, Project, Result,
    files::{self, Change},
};
use crate::{emit_checked, format, parser};
use serde::Serialize;
use serde_json::{Value, json};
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
    documentation: BTreeMap<String, super::docs::Documentation>,
    contracts: BTreeMap<String, (crate::ast::Visibility, super::index::Contract)>,
    references: Vec<(String, String, &'static str)>,
    code: Vec<u8>,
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
            .map(|(id, s)| (id, (s.visibility, s.contract)))
            .collect();
        let mut references: Vec<_> = index
            .incoming
            .into_values()
            .flatten()
            .filter(|r| r.kind != "import")
            .map(|r| (r.from, r.to, r.kind))
            .collect();
        references.sort();
        let code = if program.needs_zlib() {
            crate::native::translation(program, program.entry).map(String::into_bytes)
        } else {
            emit_checked(program, false)
        }
        .map_err(|e| self.problem(e))?;
        Ok(Evidence {
            documentation: index.documentation,
            contracts,
            references,
            code,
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
        let mut remove = BTreeMap::new();
        for unused in self.unused_imports(&index) {
            remove.insert(unused.span.start, unused.span);
        }
        // A group header by itself imports a namespace. Remove it with its
        // last member so a repair never introduces a new binding.
        for file in self.sources.iter().filter(|f| f.package == self.name) {
            if remove
                .range(file.base..file.base + file.text.len())
                .next()
                .is_none()
            {
                continue;
            }
            let parsed =
                parser::parse_at(&file.text, file.base, true).map_err(|e| self.problem(e))?;
            for group in parsed.imports.chunk_by(|a, b| a[0].span == b[0].span) {
                let first = &group[0];
                let header = first[0].span;
                let member = first.last().unwrap().span;
                if file.text[header.start - file.base..member.start - file.base].contains('\n')
                    && group
                        .iter()
                        .all(|p| remove.contains_key(&p.last().unwrap().span.start))
                {
                    remove.insert(header.start, header);
                }
            }
        }
        for at in remove.into_values() {
            let (file, local) = self.locate(at);
            // Preserve any trailing comment on a header or member.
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
    edit_with(path, mode, preview, Ok)
}

/// Convert the complete plan before installing any changes. A native path may
/// not be representable as a JSON string.
pub fn edit_json(path: &Path, mode: EditMode, preview: bool) -> Result<Value> {
    edit_with(path, mode, preview, |edits| {
        encode_edits(path, preview, edits)
    })
}

fn encode_edits(path: &Path, preview: bool, edits: Vec<Edit>) -> Result<Value> {
    let edits = serde_json::to_value(edits).map_err(|e| Problem::input(path, e))?;
    Ok(json!({"version":1,"ok":true,"preview":preview,"edits":edits,"diagnostics":[]}))
}

fn edit_with<T>(
    path: &Path,
    mode: EditMode,
    preview: bool,
    prepare: impl FnOnce(Vec<Edit>) -> Result<T>,
) -> Result<T> {
    let mut standalone = None;
    let mut project = if path.is_dir() {
        Project::open(path, Lock::Read)?
    } else {
        super::single_file(path, |path| {
            let revision = files::Revision::required(path)?;
            standalone = Some(revision.snapshot);
            Ok(revision.text)
        })?
    };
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
        return prepare(edits);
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
    let output = prepare(edits)?;
    let changes = project
        .sources
        .iter()
        .enumerate()
        .map(|(i, file)| Change {
            path: &file.path,
            original: Some((
                originals.get(&i).unwrap_or(&file.text),
                match &project.inputs {
                    Some(inputs) => &inputs.files[&file.path],
                    None => standalone.as_ref().unwrap(),
                },
            )),
            text: &file.text,
        })
        .collect::<Vec<_>>();
    let batch = files::Batch {
        changes: &changes,
        inputs: project.inputs.as_ref().map(|inputs| &inputs.files),
    };
    if preview {
        batch.check_aliases()?;
    } else {
        // An unchanged module may define the contract that justified a fix.
        // Check membership, resolution and all original input bytes again.
        batch
            .install(|| match &project.inputs {
                Some(inputs) => inputs.verify(None),
                None => super::resolve_source_path(path).map(drop),
            })?
            .keep();
    }
    Ok(output)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{ffi::OsString, fs, os::unix::ffi::OsStringExt};

    #[test]
    fn json_encoding_failure_precedes_installation() {
        // Even on filesystems requiring Unicode filenames we can inject the
        // native path at the boundary between planning and serialization.
        let path = std::env::temp_dir().join(format!("panda-edit-json-{}.pnd", std::process::id()));
        let source = "fn main()\n  uses Console\n\n  do   print(1)";
        fs::write(&path, source).unwrap();
        for mode in [EditMode::Format, EditMode::Safe] {
            let error = edit_with(&path, mode, false, |mut edits| {
                edits[0].file = OsString::from_vec(vec![0xff]).into();
                encode_edits(&path, false, edits)
            })
            .unwrap_err();
            assert_eq!(error.diagnostic["code"], "E0001");
            assert_eq!(fs::read_to_string(&path).unwrap(), source);
        }
        fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
#[test]
fn same_text_replacement_during_edit_planning_is_preserved() {
    for mode in [EditMode::Format, EditMode::Safe] {
        for package in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("demo");
            super::init(&root, false).unwrap();
            let source = root.join("src/main.pnd");
            std::fs::write(&source, "fn main()\n  uses Console\n\n  do   print(1)").unwrap();
            let input = if package { &root } else { &source };
            let error = edit_with(input, mode, false, |_| {
                let tmp = root.join("other");
                std::fs::copy(&source, &tmp).unwrap();
                std::fs::rename(tmp, &source).unwrap();
                Ok(())
            })
            .unwrap_err();
            assert!(error.rendered.contains("changed"), "{error:?}");
            assert_eq!(
                std::fs::read_to_string(&source).unwrap(),
                "fn main()\n  uses Console\n\n  do   print(1)"
            );
        }
    }
}
