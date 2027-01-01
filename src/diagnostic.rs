use serde_json::{Value, json};
use std::fmt::Write;
use unicode_width::UnicodeWidthStr;

/// Stable names and codes for tools, independent of the human wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Code(pub &'static str, pub &'static str);

macro_rules! diagnostic_codes {
    ($($name:ident => ($code:literal, $kind:literal)),+ $(,)?) => {
        impl Code {
            $(pub const $name: Self = Self($code, $kind);)+

            /// All diagnostic identities emitted by this compiler.
            pub const ALL: &'static [Self] = &[$(Self::$name),+];
        }
    };
}

diagnostic_codes! {
    INPUT => ("E0001", "input_error"),
    SYNTAX => ("E0100", "syntax_error"),
    LITERAL => ("E0101", "literal_out_of_range"),
    UNKNOWN => ("E0201", "unknown_name"),
    DUPLICATE => ("E0202", "duplicate_name"),
    PRIVATE => ("E0203", "private_declaration"),
    IMPORT => ("E0204", "invalid_import"),
    ENTRY => ("E0205", "invalid_entry"),
    TEST_ONLY => ("E0206", "test_only_call"),
    TYPE => ("E0301", "type_mismatch"),
    ARITY => ("E0302", "argument_count"),
    CONTROL => ("E0303", "invalid_control_flow"),
    EXHAUSTIVE => ("E0304", "non_exhaustive_match"),
    UNUSED_VALUE => ("E0305", "unconsumed_value"),
    CONSTANT => ("E0306", "invalid_constant"),
    LABEL => ("E0307", "argument_label"),
    MUTATION => ("E0401", "missing_write_permission"),
    EFFECT => ("E0501", "undeclared_effect"),
    MARKER => ("E0502", "missing_effect_marker"),
    PURE => ("E0503", "unexpected_effect_marker"),
    UNHANDLED => ("E0601", "unhandled_failure"),
    PROPAGATION => ("E0602", "invalid_propagation"),
    BACKEND => ("E0701", "invalid_module"),
    LIMIT => ("E0702", "target_limit"),
    PIL => ("E0703", "invalid_pil"),
    UNSUPPORTED => ("E0704", "unsupported_feature"),
    MOVE => ("E0801", "use_after_move"),
    BORROW => ("E0802", "borrow_conflict"),
    ESCAPE => ("E0803", "invalid_escape"),
    ATOMICITY => ("E0804", "write_before_failure"),
    TAKE => ("E0805", "invalid_transfer"),
    ALLOCATION => ("E0806", "forbidden_allocation"),
    UNPROVEN => ("E0807", "unproven_allocation_bound"),
    NON_SNAKE_CASE => ("E0901", "non_snake_case"),
    NON_UPPER_CAMEL_CASE => ("E0902", "non_upper_camel_case"),
    UNUSED_IMPORT => ("E0903", "unused_import"),
    UNUSED_EFFECT => ("E0904", "unused_effect"),
    LAYOUT => ("E0905", "non_canonical_layout"),
    TEST_SIGNATURE => ("E1001", "invalid_test_signature"),
    TEST_SETUP => ("E1002", "test_setup_error"),
    EXAMPLE => ("E1003", "invalid_documentation_example"),
}

/// Half-open UTF-8 byte range within one source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

pub(crate) const BUFFER_ELEMENTS: &[&str] = &["T is a storable value or Byte"];

impl Span {
    pub(crate) fn unsupported_element(self, container: &str, element: &str) -> Diagnostic {
        self.issue(Code::UNSUPPORTED, format!(
            "'{element}' cannot be stored in {container}. Expected an ordinary value type or Byte"
        )).with(json!({"feature":container, "requested":element, "supported": BUFFER_ELEMENTS}))
    }

    pub(crate) fn through(self, last: Span) -> Span {
        Span {
            start: self.start,
            end: last.end,
        }
    }

    pub(crate) fn error(self, message: impl Into<String>) -> Diagnostic {
        self.issue(Code::SYNTAX, message)
    }

    pub(crate) fn unhandled_result(
        self,
        message: String,
        errors: &[usize],
        declared: &[usize],
        enums: &[crate::ir::Enum],
    ) -> Diagnostic {
        let names: Vec<_> = errors.iter().map(|&id| &enums[id].name).collect();
        let propagate = errors.iter().all(|id| declared.contains(id));
        self.issue(Code::UNHANDLED, message).with(json!({
            "failureTypes":names, "canPropagate":propagate,
            "reviewOptions":["match","try","passResult"],
        }))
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
    edits: Vec<(Span, &'static str)>,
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

    pub(crate) fn field(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.details.get_or_insert_with(Default::default).fields[key] = value.into();
        self
    }

    pub(crate) fn enclosing(mut self, name: String, span: Span) -> Self {
        self.details.get_or_insert_with(Default::default).function = Some((name, span));
        self
    }

    pub(crate) fn suggest_edit(mut self, span: Span, text: &'static str) -> Self {
        self.details
            .get_or_insert_with(Default::default)
            .edits
            .push((span, text));
        self
    }

    fn suggest_insertion(self, start: usize, text: &'static str) -> Self {
        self.suggest_edit(Span { start, end: start }, text)
    }

    pub(crate) fn suggest_mut(self, start: usize) -> Self {
        self.suggest_insertion(start, "mut ")
    }

    pub(crate) fn suggest_marker(self, chain_end: Option<usize>) -> Self {
        let start = self.span.start;
        if let Some(end) = chain_end {
            self.suggest_insertion(start, "(do ")
                .suggest_insertion(end, ")")
        } else {
            self.suggest_insertion(start, "do ")
        }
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
            if !details.edits.is_empty() {
                let edits: Vec<_> = details
                    .edits
                    .iter()
                    .map(|&(span, text)| {
                        let mut edit = location(span);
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
        if matches!(
            self.code,
            Code::TEST_SIGNATURE | Code::TEST_SETUP | Code::EXAMPLE
        ) {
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
            if let Some(signature) = details.fields["callSignature"].as_str() {
                writeln!(out, "  signature: {signature}").unwrap();
            }
            let import = &details.fields["importCandidate"];
            if let (Some(path), Some(signature)) =
                (import["path"].as_str(), import["signature"].as_str())
            {
                writeln!(
                    out,
                    "  standard library candidate: use {path}  ({signature})"
                )
                .unwrap();
            }
            if let Some(filter) = details.fields["catalogFilter"].as_str() {
                writeln!(out, "  see: panda capabilities {filter} --json").unwrap();
            }
        }
        out
    }
}

pub(crate) type Result<T> = std::result::Result<T, Diagnostic>;
