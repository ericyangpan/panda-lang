//! Lint checks never edit a public contract. Requiring a capability
//! at a call is determined by the callee's declared upper bound.
use super::{
    Answer, Lock, Project, Result,
    index::{Checked, Contract, Index},
    input,
};
use crate::{Code, Diagnostic, Span, ast, bindings::Scopes, format, parser};
use serde_json::json;
use std::{
    collections::BTreeSet,
    fmt::Write,
    path::{Path, PathBuf},
};

/// Check a standalone program or a project without updating its lockfile.
pub fn lint(path: &Path, policy: Lock) -> Result<(bool, Answer)> {
    let policy = if policy == Lock::Locked {
        Lock::Locked
    } else {
        Lock::Read
    };
    input(path, policy, super::read_utf8)?.lint()
}

#[derive(Clone, Copy)]
enum Case {
    Snake,
    UpperCamel,
}

impl Case {
    fn check(self, kind: &str, name: &str, span: Span) -> Option<Diagnostic> {
        let normalized = crate::nfc(name);
        let name_stem = normalized.as_ref();
        let stem = if matches!(kind, "function" | "method") {
            name_stem.strip_suffix(['!', '?']).unwrap_or(name_stem)
        } else {
            name_stem
        };
        let bare = stem.strip_prefix('_').unwrap_or(stem);
        let (code, expected, valid) = match self {
            Self::Snake => (
                Code::NON_SNAKE_CASE,
                "snake_case",
                crate::identifier::snake_case(stem)
                    && (kind != "source file" || super::names::identifier(stem)),
            ),
            Self::UpperCamel => (
                Code::NON_UPPER_CAMEL_CASE,
                "UpperCamelCase",
                crate::identifier::upper_camel_case(stem),
            ),
        };
        if valid && !bare.is_empty() && !stem.ends_with(['!', '?']) {
            return None;
        }
        Some(
            span.issue(code, format!("{kind} '{name}' must use {expected}"))
                .with(json!({"name":name, "declaration":kind, "expected":expected})),
        )
    }
}

// A file-level error has a path instead of a position in the linked source map.
type LintErrors = Vec<(Option<PathBuf>, Diagnostic)>;

pub(super) struct LintReport {
    pub text: String,
    pub diagnostics: Vec<serde_json::Value>,
}

// Only a fresh local target introduces a binding. Its initializer can itself
// contain suites, so visit those before putting the target in scope.
#[derive(Default)]
struct Bindings {
    scopes: Scopes<()>,
    spans: Vec<Span>,
}

impl Bindings {
    fn declare(&mut self, name: &ast::Name) {
        if name.text == "@" || name.text.starts_with('$') {
            return;
        }
        // A duplicate declaration has its own spelling and source location.
        // Keep the original binding visible for subsequent assignments.
        self.spans.push(name.span);
        if self.scopes.lookup(name).is_none() {
            self.scopes.insert(name, ());
        }
    }

    fn block<'a>(
        &mut self,
        body: &ast::Block,
        parameters: impl IntoIterator<Item = &'a ast::Name>,
    ) {
        self.scopes.enter();
        for name in parameters {
            self.declare(name);
        }
        for line in body {
            self.line(line);
        }
        self.scopes.leave();
    }

    // Assignments and suites occur only in line position or as an initializer.
    fn line(&mut self, expr: &ast::Expr) {
        use ast::Kind::*;
        match &expr.kind {
            Closure { params, body } => self.block(body, params.iter().map(|p| &p.name)),
            Sequence(body) => self.block(body, None),
            Discard(inner) => self.line(inner),
            Assign {
                mode,
                target,
                value,
                ..
            } => {
                self.line(value);
                if let Some(name) = self.scopes.declaration(*mode, target) {
                    self.declare(name);
                }
            }
            Loop {
                control,
                body,
                otherwise,
            } => {
                let item = match control {
                    ast::Loop::For(name, _) => Some(name),
                    _ => None,
                };
                self.block(body, item);
                self.block(otherwise, None);
            }
            If {
                then, otherwise, ..
            } => {
                self.block(then, None);
                self.block(otherwise, None);
            }
            Switch { arms, .. } => {
                fn bindings<'a>(p: &'a ast::Pattern, out: &mut Vec<&'a ast::Name>) {
                    for (_, child) in &p.fields {
                        if child.binding() {
                            out.push(&child.name)
                        }
                        bindings(child, out);
                    }
                }
                for (pattern, arm) in arms {
                    let mut names = Vec::new();
                    bindings(pattern, &mut names);
                    self.block(arm, names);
                }
            }
            _ => {}
        }
    }
}

impl Project {
    fn lint_paths(&self, errors: &mut LintErrors) {
        use Case::Snake;
        let mut path_name = |kind, name: &str, path: &Path| {
            if let Some(error) = Snake.check(kind, name, Span { start: 0, end: 0 }) {
                errors.push((Some(path.to_owned()), error));
            }
        };
        if self.packages.is_empty() {
            if let Some(stem) = self.root.file_stem().and_then(|s| s.to_str()) {
                path_name("source file", stem, &self.root);
            }
        } else {
            path_name(
                "package",
                &self.name,
                &self.root.join(super::names::MANIFEST),
            );
            let mut checked = BTreeSet::new();
            for file in self.sources.iter().filter(|f| f.package == self.name) {
                let mut path = self.root.join("src");
                for part in file.module.split('.').filter(|p| !p.is_empty()) {
                    path.push(part);
                    if checked.insert(path.clone()) {
                        path_name("module", part, &path);
                    }
                }
                path_name(
                    "source file",
                    file.path.file_stem().unwrap().to_str().unwrap(),
                    &file.path,
                );
            }
        }
    }

    fn lint_names(&self, module: &ast::Module, errors: &mut LintErrors) {
        use Case::*;
        // Read the original spelling, before qualification by the linker.
        let mut check = |case: Case, kind, span| {
            let (file, local) = self.locate(span);
            if file.package == self.name
                && let Some(error) = case.check(kind, &file.text[local.start..local.end], span)
            {
                errors.push((None, error));
            }
        };
        for (name, _) in &module.constants {
            check(Snake, "constant", name.span);
        }
        for record in &module.records {
            check(UpperCamel, "type", record.name.span);
            for param in &record.generics {
                check(UpperCamel, "type parameter", param.span);
            }
            for field in &record.fields {
                check(Snake, "field", field.name.span);
            }
        }
        for enumeration in &module.enums {
            check(UpperCamel, "type", enumeration.name.span);
            for f in enumeration.payloads.iter().flatten() {
                check(Snake, "payload", f.name.span);
            }
            for variant in &enumeration.variants {
                check(UpperCamel, "variant", variant.span);
            }
        }
        for d in &module.domains {
            check(UpperCamel, "type", d.name.span);
        }
        for view in &module.interfaces {
            if view.name.text.starts_with("std.") {
                continue;
            }
            check(UpperCamel, "interface", view.name.span);
        }
        for member in module
            .interfaces
            .iter()
            .flat_map(|i| &i.associated)
            .chain(module.implementations.iter().flat_map(|i| &i.associated))
        {
            check(UpperCamel, "associated declaration", member.name.span);
        }
        for (alias, _) in &module.restrictions {
            check(UpperCamel, "restriction group", alias.span);
        }
        for (alias, _) in &module.errors {
            check(UpperCamel, "error group", alias.span);
        }
        for (alias, _) in &module.effects {
            check(UpperCamel, "effect alias", alias.span);
        }
        let mut bindings = Bindings::default();
        for f in &module.functions {
            if f.name.text.starts_with("std.")
                || f.owner.as_ref().is_some_and(|o| o.text.starts_with("std."))
                || f.implementation
                    .as_ref()
                    .is_some_and(|v| v.text.starts_with("std.") && v.span == f.name.span)
                || module
                    .implementations
                    .iter()
                    .any(|i| i.derive == Some(f.name.span))
                || self.locate(f.name.span).0.package != self.name
            {
                continue;
            }
            for param in &f.params {
                if let Some(label) = &param.label
                    && label.span != param.name.span
                {
                    check(Snake, "parameter label", label.span);
                }
            }
            bindings.block(&f.body, f.params.iter().map(|p| &p.name));
            check(
                Snake,
                if f.owner.is_some() {
                    "method"
                } else {
                    "function"
                },
                f.name.span,
            );
        }
        for span in bindings.spans {
            check(Snake, "binding", span);
        }
    }

    pub fn lint(&self) -> Result<(bool, Answer)> {
        let (mut lint, checked) = self.analyze_lint(None);
        let ok = checked.is_ok() && lint.diagnostics.is_empty();
        let mut json = json!({"version":1,"ok":ok,"diagnostics":lint.diagnostics});
        if checked.is_err() {
            json["status"] = json!("blocked");
            json["prerequisite"] = json!("check");
            if !lint.text.is_empty() {
                lint.text.push('\n');
            }
            lint.text
                .push_str("Semantic lint rules blocked by check. Run 'panda check' for details.");
        }
        Ok((
            ok,
            Answer {
                text: lint.text,
                json,
            },
        ))
    }

    // Only verify consumes the compiler diagnostic or executes the checked program.
    pub(super) fn analyze_lint(
        &self,
        host: Option<super::WorkerHost>,
    ) -> (LintReport, Result<Checked>) {
        let mut errors = vec![];
        self.lint_paths(&mut errors);
        let checked = self.checked_index(None).and_then(|(index, checked)| {
            if let Some(host) = host {
                let at = checked
                    .module
                    .entry
                    .map(|i| checked.module.functions[i].name.span)
                    .unwrap_or(Span { start: 0, end: 0 });
                host.compile(&checked.program, at)
                    .map_err(|e| self.problem(e))?;
            }
            self.lint_names(&checked.module, &mut errors);
            self.lint_semantics(&index, &mut errors);
            Ok(checked)
        });
        for file in self.sources.iter().filter(|f| f.package == self.name) {
            if checked.is_err() {
                // Failed linking or checking may leave other modules fully parseable.
                let Ok(unit) = parser::parse_at(&file.text, file.base, !self.packages.is_empty())
                else {
                    continue;
                };
                self.lint_names(&unit.module, &mut errors);
            }
            Self::lint_layout(file, &mut errors);
        }
        (self.lint_report(errors), checked)
    }

    fn lint_semantics(&self, index: &Index<'_>, errors: &mut LintErrors) {
        for (id, symbol) in &index.symbols {
            if self.locate(symbol.span).0.package != self.name {
                continue;
            }
            let Contract::Function {
                effects: Some(declared),
                requirement: false,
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
            errors.push((
                None,
                symbol.span.issue(Code::UNUSED_EFFECT, message).with(json!({
                    "declaredEffects":declared, "requiredEffects":needs, "unusedEffects":unused,
                })),
            ));
        }
        errors.extend(
            self.unused_imports(index)
                .into_iter()
                .map(|error| (None, error)),
        );
    }

    pub(super) fn unused_imports(&self, index: &Index<'_>) -> Vec<Diagnostic> {
        let mut unused: Vec<_> = index
            .unused_modules
            .iter()
            .filter(|e| self.locate(e.span).0.package == self.name)
            .map(|e| {
                e.span
                    .issue(Code::UNUSED_IMPORT, format!("unused import '{}'", e.text))
            })
            .collect();
        for (id, refs) in &index.incoming {
            let used: BTreeSet<_> = refs
                .iter()
                .filter(|r| {
                    r.kind != "import" && index.qualified_refs.get(&r.span.start) != Some(id)
                })
                .map(|r| self.locate(r.span).0.base)
                .collect();
            for r in refs.iter().filter(|r| r.kind == "import") {
                let file = self.locate(r.span).0;
                if file.package == self.name && !used.contains(&file.base) {
                    unused.push(
                        r.span
                            .issue(Code::UNUSED_IMPORT, format!("unused import '{id}'")),
                    );
                }
            }
        }
        unused
    }

    fn lint_layout(file: &super::Source, errors: &mut LintErrors) {
        let pretty = match format::format(&file.text) {
            Ok(text) if text == file.text => return,
            Ok(text) => text,
            Err(error) => {
                errors.push((
                    None,
                    Span {
                        start: file.base,
                        end: file.base,
                    }
                    .issue(Code::LAYOUT, error.message),
                ));
                return;
            }
        };
        let offset = file
            .text
            .char_indices()
            .zip(pretty.chars())
            .find_map(|((at, ch), expected)| (ch != expected).then_some(at))
            .unwrap_or_else(|| file.text.len().min(pretty.len()));
        let start = file.base + offset;
        errors.push((
            None,
            Span { start, end: start }.issue(Code::LAYOUT, "noncanonical layout, run 'panda fmt'"),
        ));
    }

    fn lint_report(&self, mut errors: LintErrors) -> LintReport {
        errors.sort_by_key(|(path, error)| path.is_none().then_some(error.span.start));
        let mut text = String::new();
        let mut diagnostics = Vec::with_capacity(errors.len());
        for (path, error) in errors {
            let location = if let Some(path) = path {
                let path = path.to_string_lossy();
                diagnostics.push(error.json(&path));
                path.into_owned()
            } else {
                diagnostics.push(error.json_mapped(|s| self.location(s)));
                self.describe(error.span)
            };
            writeln!(
                text,
                "{location}: error[{}]: {}",
                error.code.0, error.message
            )
            .unwrap();
        }
        LintReport {
            text: text.trim_end().into(),
            diagnostics,
        }
    }
}
