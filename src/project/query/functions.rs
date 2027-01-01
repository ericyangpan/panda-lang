//! Compare two named functions without interpreting whitespace, comments or
//! offsets as evidence of a change. Lex each source at most once per revision.
use super::Project;
use crate::{
    Span, format,
    lexer::{self, Kind, Token},
};
use std::collections::BTreeMap;

struct SourceTokens<'a> {
    project: &'a Project,
    files: BTreeMap<usize, Vec<Token<'a>>>,
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    // The index and this token stream share one parsed source snapshot.
    normalize(lexer::lex(text).expect("indexed source has already been lexed"))
}

pub(in crate::project) fn same_example_tokens(x: &str, y: &str) -> bool {
    let (Ok(a), Ok(b)) = (lexer::lex(x), lexer::lex(y)) else {
        return false;
    };
    format::same_tokens(&normalize(a), &normalize(b))
}

fn normalize(tokens: Vec<Token<'_>>) -> Vec<Token<'_>> {
    use Kind::*;
    if !tokens.iter().any(|t| t.kind == Symbol("|>")) {
        return tokens;
    }
    // A pipeline may continue past the first newline of an expression
    // body. Join just those continuation lines, leaving block layout intact.
    let mut result: Vec<Token<'_>> = Vec::with_capacity(tokens.len());
    let mut continuation = false;
    for token in tokens {
        if token.kind == Symbol("|>") {
            if result.last().is_some_and(|t| t.kind == Indent) {
                result.pop();
                continuation = true;
            }
            if result.last().is_some_and(|t| t.kind == Newline) {
                result.pop();
            }
        } else if continuation && token.kind == Dedent {
            continuation = false;
            continue;
        }
        result.push(token);
    }
    result
}

impl<'a> SourceTokens<'a> {
    fn new(project: &'a Project) -> Self {
        Self {
            project,
            files: BTreeMap::new(),
        }
    }

    fn function(&mut self, name: Span) -> Option<Function<'_, 'a>> {
        let (file, local) = self.project.locate(name);
        if file.bundle.is_some() {
            return None;
        }
        let tokens = self
            .files
            .entry(file.base)
            .or_insert_with(|| tokens(&file.text));
        let start = tokens.partition_point(|token| token.span.start < local.start);
        if tokens.get(start)?.span != local
            || tokens.get(start.checked_sub(1)?)?.kind != Kind::Word("fn")
        {
            return None; // A synthetic declaration has no source-level body.
        }
        Function::read(&tokens[start..])
    }
}

struct Function<'t, 'a> {
    signature: &'t [Token<'a>],
    body: &'t [Token<'a>],
}

impl<'t, 'a> Function<'t, 'a> {
    fn read(tokens: &'t [Token<'a>]) -> Option<Self> {
        use Kind::*;
        let end = tokens
            .iter()
            .position(|t| matches!(t.kind, Newline | Symbol("=>")))?;
        let signature = &tokens[..end];
        let rest = &tokens[end + 1..];
        let body = if tokens[end].kind == Symbol("=>") {
            // Include the same logical newline as a single-expression block.
            &rest[..=rest.iter().position(|t| t.kind == Newline)?]
        } else if rest.first()?.kind == Indent {
            let mut level = 1;
            let block = &rest[1..];
            let end = block.iter().position(|t| {
                match t.kind {
                    Indent => level += 1,
                    Dedent => level -= 1,
                    _ => {}
                }
                level == 0
            })?;
            &block[..end]
        } else {
            &[] // Interface requirement without clauses.
        };
        Some(Self { signature, body })
    }
}

pub(super) struct FunctionComparison<'a> {
    before: SourceTokens<'a>,
    after: SourceTokens<'a>,
}

impl<'a> FunctionComparison<'a> {
    pub(super) fn new(baseline: &'a Project, current: &'a Project) -> Self {
        Self {
            before: SourceTokens::new(baseline),
            after: SourceTokens::new(current),
        }
    }

    /// Spans identify the name token in each revision. Compare resolved
    /// references separately because imports can redirect unchanged calls.
    pub(super) fn same_function(&mut self, before: Span, after: Span) -> bool {
        match (self.before.function(before), self.after.function(after)) {
            (Some(a), Some(b)) => {
                format::same_tokens(a.signature, b.signature) && format::same_tokens(a.body, b.body)
            }
            _ => false,
        }
    }
}
