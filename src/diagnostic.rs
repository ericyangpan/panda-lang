use serde_json::{Value, json};
use std::fmt::Write;
use unicode_width::UnicodeWidthStr;

/// Stable names and codes for tools, independent of the human wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Code(pub &'static str, pub &'static str);

impl Code {
    pub const INPUT: Self = Self("E0001", "input_error");
    pub const SYNTAX: Self = Self("E0100", "syntax_error");
    pub const LITERAL: Self = Self("E0101", "literal_out_of_range");
    pub const UNKNOWN: Self = Self("E0201", "unknown_name");
    pub const DUPLICATE: Self = Self("E0202", "duplicate_name");
    pub const PRIVATE: Self = Self("E0203", "private_declaration");
    pub const IMPORT: Self = Self("E0204", "invalid_import");
    pub const TYPE: Self = Self("E0301", "type_mismatch");
    pub const ARITY: Self = Self("E0302", "argument_count");
    pub const CONTROL: Self = Self("E0303", "invalid_control_flow");
    pub const EXHAUSTIVE: Self = Self("E0304", "non_exhaustive_match");
    pub const MUTATION: Self = Self("E0401", "missing_write_permission");
    pub const EFFECT: Self = Self("E0501", "undeclared_effect");
    pub const MARKER: Self = Self("E0502", "missing_effect_marker");
    pub const PURE: Self = Self("E0503", "unexpected_effect_marker");
    pub const UNHANDLED: Self = Self("E0601", "unhandled_failure");
    pub const PROPAGATION: Self = Self("E0602", "invalid_propagation");
    pub const BACKEND: Self = Self("E0701", "invalid_module");
    pub const LIMIT: Self = Self("E0702", "target_limit");
    pub const MOVE: Self = Self("E0801", "use_after_move");
    pub const BORROW: Self = Self("E0802", "borrow_conflict");
    pub const ESCAPE: Self = Self("E0803", "invalid_escape");
    pub const ATOMICITY: Self = Self("E0804", "write_before_failure");
    pub const TAKE: Self = Self("E0805", "invalid_transfer");
    pub const NON_SNAKE_CASE: Self = Self("E0901", "non_snake_case");
    pub const NON_UPPER_CAMEL_CASE: Self = Self("E0902", "non_upper_camel_case");
    pub const UNUSED_IMPORT: Self = Self("E0903", "unused_import");
    pub const UNUSED_EFFECT: Self = Self("E0904", "unused_effect");
    pub const LAYOUT: Self = Self("E0905", "non_canonical_layout");
    pub const TEST_SIGNATURE: Self = Self("E1001", "invalid_test_signature");
    pub const TEST_SETUP: Self = Self("E1002", "test_setup_error");
}

/// Half-open UTF-8 byte range within one source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub(crate) fn through(self, last: Span) -> Span {
        Span {
            start: self.start,
            end: last.end,
        }
    }

    pub(crate) fn error(self, message: impl Into<String>) -> Diagnostic {
        self.issue(Code::SYNTAX, message)
    }

    pub(crate) fn issue(self, code: Code, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            code,
            details: None,
            span: self,
            message: message.into(),
            related: None,
        }
    }
}

#[derive(Debug, Default)]
struct Details {
    fields: Value,
    function: Option<(String, Span)>,
    extra: Vec<(Span, String)>,
    insertions: Vec<(usize, &'static str)>,
}

#[derive(Debug)]
pub struct Diagnostic {
    pub code: Code,
    details: Option<Box<Details>>,
    pub span: Span,
    pub message: String,
    pub related: Option<(Span, String)>,
}

impl Diagnostic {
    pub fn input(offset: usize, message: impl Into<String>) -> Self {
        Span {
            start: offset,
            end: offset,
        }
        .issue(Code::INPUT, message)
    }

    pub(crate) fn with(mut self, details: Value) -> Self {
        self.details.get_or_insert_with(Default::default).fields = details;
        self
    }

    pub(crate) fn enclosing(mut self, name: String, span: Span) -> Self {
        self.details.get_or_insert_with(Default::default).function = Some((name, span));
        self
    }

    pub(crate) fn suggest_mut(mut self, start: usize) -> Self {
        self.details
            .get_or_insert_with(Default::default)
            .insertions
            .push((start, "mut "));
        self
    }

    pub(crate) fn suggest_marker(mut self, chain_end: Option<usize>) -> Self {
        let edits = &mut self.details.get_or_insert_with(Default::default).insertions;
        if let Some(end) = chain_end {
            edits.push((self.span.start, "(do "));
            edits.push((end, ")"));
        } else {
            edits.push((self.span.start, "do "));
        }
        self
    }

    /// One diagnostic inside the versioned check response.
    pub fn json(&self, path: &str) -> Value {
        self.json_mapped(|span| json!({"file":path, "startByte":span.start, "endByte":span.end}))
    }

    pub(crate) fn json_mapped(&self, location: impl Fn(Span) -> Value) -> Value {
        let mut item = json!({
            "code":self.code.0, "kind":self.code.1, "severity":"error",
            "message":self.message, "primary":location(self.span),
        });
        let related: Vec<_> = self
            .related
            .iter()
            .chain(self.details.iter().flat_map(|details| &details.extra))
            .map(|(span, message)| json!({"location":location(*span),"message":message}))
            .collect();
        if !related.is_empty() {
            item["related"] = Value::Array(related);
        }
        if let Some(details) = &self.details {
            if let Some((name, at)) = &details.function {
                item["enclosingFunction"] = json!({"name":name,"location":location(*at)});
            }
            if let Some(fields) = details.fields.as_object() {
                item.as_object_mut().unwrap().extend(fields.clone());
            }
            if !details.insertions.is_empty() {
                let edits: Vec<_> = details
                    .insertions
                    .iter()
                    .map(|&(offset, text)| {
                        let mut edit = location(Span {
                            start: offset,
                            end: offset,
                        });
                        edit["text"] = json!(text);
                        edit
                    })
                    .collect();
                item["suggestions"] = json!([{"applicability":"review", "edits":edits}]);
            }
        }
        item
    }

    pub(crate) fn note(mut self, span: Span, message: impl Into<String>) -> Self {
        if self.related.is_none() {
            self.related = Some((span, message.into()));
        } else {
            self.details
                .get_or_insert_with(Default::default)
                .extra
                .push((span, message.into()));
        }
        self
    }

    /// Format locations as one-based lines and Unicode scalar columns.
    pub fn render(&self, path: &str, source: &str) -> String {
        self.render_mapped(|span| (path, source, span))
    }

    pub(crate) fn render_mapped<'a>(
        &self,
        resolve: impl Fn(Span) -> (&'a str, &'a str, Span),
    ) -> String {
        let mut out = String::new();
        let mut label = |span: Span, kind: &str, message: &str| {
            let (path, source, span) = resolve(span);
            let prefix = &source[..span.start];
            let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
            let start = prefix.rfind('\n').map_or(0, |i| i + 1);
            let preceding = &source[start..span.start];
            let col = preceding.chars().count() + 1;
            let text = source[start..].lines().next().unwrap_or("");
            let width = source[span.start..span.end]
                .lines()
                .next()
                .map_or(1, |s| s.width().max(1));
            writeln!(out, "{path}:{line}:{col}: {kind}: {message}").unwrap();
            if !text.is_empty() {
                writeln!(out, "  {text}").unwrap();
                writeln!(
                    out,
                    "  {}{}",
                    " ".repeat(preceding.width()),
                    "^".repeat(width)
                )
                .unwrap();
            }
        };
        if matches!(self.code, Code::TEST_SIGNATURE | Code::TEST_SETUP) {
            label(self.span, &format!("error[{}]", self.code.0), &self.message);
        } else {
            label(self.span, "error", &self.message);
        }
        if let Some((span, message)) = &self.related {
            label(*span, "note", message);
        }
        if let Some(details) = &self.details {
            for (span, message) in &details.extra {
                label(*span, "note", message);
            }
        }
        out
    }
}

pub(crate) type Result<T> = std::result::Result<T, Diagnostic>;
