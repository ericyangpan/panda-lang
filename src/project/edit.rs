//! Source rewrites are prepared against one revision. The safe repair pass
//! tolerates only redundant pure-call markers, then strictly checks the
//! entire edited program and compares the generated Wasm before writing.
use super::{
    Lock, Problem, Project, Result, Source,
    files::{self, Change},
    link::Linked,
};
use crate::{Span, check, emit_checked, format, parser};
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

fn input(path: &Path) -> Result<Project> {
    if path.is_dir() {
        return Project::open(path, Lock::Read);
    }
    Ok(Project {
        root: path.to_owned(),
        name: String::new(),
        packages: BTreeMap::new(),
        sources: vec![Source {
            path: path.to_owned(),
            text: files::required(path)?,
            package: String::new(),
            module: String::new(),
            base: 0,
        }],
    })
}

impl Project {
    fn edit_program(&self, markers: Option<&mut Vec<Span>>) -> Result<Vec<u8>> {
        let linked = if self.packages.is_empty() {
            Linked {
                module: crate::parse(&self.sources[0].text).map_err(|e| self.problem(e))?,
                public: Default::default(),
            }
        } else {
            self.link().map_err(|e| self.problem(e))?
        };
        let checked = match markers {
            Some(markers) => check::repair(&linked.module, markers),
            None => check::lower(&linked.module),
        }
        .and_then(|m| self.validate(&linked, m, true))
        .map_err(|e| self.problem(e))?;
        emit_checked(&checked, false).map_err(|e| self.problem(e))
    }
}

/// With preview enabled this returns the complete edit set without writing
/// files. Positions refer to the original revision. Apply in reverse order.
pub fn edit(path: &Path, mode: EditMode, preview: bool) -> Result<Vec<Edit>> {
    let mut project = input(path)?;
    let mut markers = vec![];
    let before = if mode == EditMode::Safe {
        let bytes = project.edit_program(Some(&mut markers))?;
        if markers.is_empty() {
            return Ok(vec![]);
        }
        markers.sort_by_key(|at| at.start);
        markers.dedup();
        Some(bytes)
    } else {
        None
    };
    let mut originals = BTreeMap::new();
    let mut edits = vec![];
    let mut markers = markers.into_iter().peekable();
    for (index, file) in project.sources.iter_mut().enumerate() {
        if file.package != project.name {
            if markers
                .peek()
                .is_some_and(|m| m.start <= file.base + file.text.len())
            {
                return Err(Problem::input(
                    &file.path,
                    "automatic fixes cannot edit dependencies",
                ));
            }
            continue;
        }
        let mut replacements = vec![];
        if mode == EditMode::Format {
            let fail = |e: crate::Diagnostic| {
                let name = file.path.to_string_lossy();
                Problem {
                    rendered: e.render(&name, &file.text),
                    diagnostic: e.json(&name),
                }
            };
            parser::parse_at(&file.text, 0, !project.packages.is_empty()).map_err(fail)?;
            let text = format::format(&file.text).map_err(fail)?;
            if file.text != text {
                replacements.push(Replacement {
                    start_byte: 0,
                    end_byte: file.text.len(),
                    text,
                });
            }
        } else {
            while let Some(at) = markers.next_if(|m| m.start <= file.base + file.text.len()) {
                let start_byte = at.start - file.base;
                let end = at.end - file.base;
                if file.text.get(start_byte..end) != Some("do") {
                    return Err(Problem::input(
                        &file.path,
                        "expected the original do marker",
                    ));
                }
                let end_byte = file.text.len() - file.text[end..].trim_start_matches(' ').len();
                replacements.push(Replacement {
                    start_byte,
                    end_byte,
                    text: String::new(),
                });
            }
        }
        if replacements.is_empty() {
            continue;
        }
        let mut text = file.text.clone();
        for r in replacements.iter().rev() {
            text.replace_range(r.start_byte..r.end_byte, &r.text);
        }
        edits.push(Edit {
            file: file.path.clone(),
            sha256: format!("{:x}", Sha256::digest(file.text.as_bytes())),
            replacements,
        });
        originals.insert(index, std::mem::replace(&mut file.text, text));
    }
    project.rebase();
    if let Some(bytes) = before
        && project.edit_program(None)? != bytes
    {
        return Err(Problem::input(
            path,
            "repair would change the generated program",
        ));
    }
    if !preview && !edits.is_empty() {
        // An unchanged module may define the contract that justified a fix.
        // Check membership, resolution and all original input bytes again.
        let fresh = input(path)?;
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
