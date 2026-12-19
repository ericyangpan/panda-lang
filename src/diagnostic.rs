use std::fmt::Write;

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
        Diagnostic {
            span: self,
            message: message.into(),
            related: None,
        }
    }
}

#[derive(Debug)]
pub struct Diagnostic {
    pub span: Span,
    pub message: String,
    pub related: Option<(Span, String)>,
}

impl Diagnostic {
    pub(crate) fn note(mut self, span: Span, message: impl Into<String>) -> Self {
        self.related = Some((span, message.into()));
        self
    }

    /// Format locations as one-based lines and Unicode scalar columns.
    pub fn render(&self, path: &str, source: &str) -> String {
        let mut out = String::new();
        let mut label = |span: Span, kind: &str, message: &str| {
            let prefix = &source[..span.start];
            let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
            let start = prefix.rfind('\n').map_or(0, |i| i + 1);
            let col = source[start..span.start].chars().count() + 1;
            let text = source[start..].lines().next().unwrap_or("");
            let width = source[span.start..span.end]
                .lines()
                .next()
                .map_or(1, |s| s.chars().count().max(1));
            writeln!(out, "{path}:{line}:{col}: {kind}: {message}").unwrap();
            if !text.is_empty() {
                writeln!(out, "  {text}").unwrap();
                writeln!(out, "  {}{}", " ".repeat(col - 1), "^".repeat(width)).unwrap();
            }
        };
        label(self.span, "error", &self.message);
        if let Some((span, message)) = &self.related {
            label(*span, "note", message);
        }
        out
    }
}

pub(crate) type Result<T> = std::result::Result<T, Diagnostic>;
