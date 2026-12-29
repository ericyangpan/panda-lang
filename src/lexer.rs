use std::fmt;

use crate::{Span, diagnostic::Result};
use unicode_ident::{is_xid_continue, is_xid_start};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'s> {
    Word(&'s str),
    Number(&'s str),
    Symbol(&'s str),
    Newline,
    Indent,
    Dedent,
    Eof,
}

impl fmt::Display for Kind<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Word(s) | Self::Number(s) | Self::Symbol(s) => write!(f, "'{s}'"),
            Self::Newline => write!(f, "end of line"),
            Self::Indent => write!(f, "an indented block"),
            Self::Dedent => write!(f, "end of block"),
            Self::Eof => write!(f, "end of file"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'s> {
    pub kind: Kind<'s>,
    pub span: Span,
}

pub(crate) fn ignorable(text: &str) -> Option<(usize, char)> {
    let set =
        icu_properties::CodePointSetData::new::<icu_properties::props::DefaultIgnorableCodePoint>();
    text.char_indices()
        .find(|&(_, c)| !c.is_ascii() && set.contains(c))
}

pub fn lex(source: &str) -> Result<Vec<Token<'_>>> {
    use Kind::*;
    let mut tokens = Vec::new();
    let mut levels = vec![0];
    let mut offset = 0;
    for raw in source.split_inclusive('\n') {
        let base = offset;
        offset += raw.len();
        let line = raw
            .strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .unwrap_or(raw);
        let code = line.split('#').next().unwrap().trim_end_matches(' ');
        if let Some((index, c)) = ignorable(code) {
            let start = base + index;
            return Err(Span {
                start,
                end: start + c.len_utf8(),
            }
            .error(format!(
                "default-ignorable character U+{:04X} is not allowed in identifiers",
                c as u32
            )));
        }
        if code.is_empty() {
            continue;
        }
        let indent = code.len() - code.trim_start_matches(' ').len();
        let margin = Span {
            start: base,
            end: base + indent,
        };
        if indent > *levels.last().unwrap() {
            if levels.len() > 64 {
                return Err(margin.error("block nesting limit exceeded"));
            }
            levels.push(indent);
            tokens.push(Token {
                kind: Indent,
                span: margin,
            });
        } else {
            while indent < *levels.last().unwrap() {
                levels.pop();
                tokens.push(Token {
                    kind: Dedent,
                    span: margin,
                });
            }
            if indent != *levels.last().unwrap() {
                return Err(margin.error("indentation does not match any outer block"));
            }
        }

        let first = tokens.len();
        let mut chars = code.char_indices().peekable();
        while let Some((i, ch)) = chars.next() {
            let start = base + i;
            // Also bound left-associative trees that do not increase parser recursion.
            if tokens.len() - first >= 256 && ch != ' ' {
                return Err(Span {
                    start,
                    end: start + ch.len_utf8(),
                }
                .error("line exceeds 256 tokens"));
            }
            let kind = match ch {
                ' ' => continue,
                '\t' => {
                    return Err(Span {
                        start,
                        end: start + 1,
                    }
                    .error("use spaces instead of tabs"));
                }
                '0'..='9' => {
                    while chars.next_if(|(_, c)| c.is_ascii_digit()).is_some() {}
                    Number(&code[i..chars.peek().map_or(code.len(), |p| p.0)])
                }
                c if c == '_' || is_xid_start(c) => {
                    while chars.next_if(|(_, c)| is_xid_continue(*c)).is_some() {}
                    chars.next_if(|(_, c)| matches!(c, '?' | '!'));
                    Word(&code[i..chars.peek().map_or(code.len(), |p| p.0)])
                }
                '|' | '@' | '(' | ')' | '[' | ']' | ',' | ':' | '+' | '-' | '*' | '<' | '>'
                | '=' | '.' => {
                    chars.next_if(|(_, c)| {
                        matches!(
                            (ch, *c),
                            ('.', '.')
                                | ('-', '>')
                                | ('-' | '+' | '*' | '=', '=')
                                | ('<' | '>', '=')
                        )
                    });
                    Symbol(&code[i..chars.peek().map_or(code.len(), |p| p.0)])
                }
                _ => {
                    return Err(Span {
                        start,
                        end: start + ch.len_utf8(),
                    }
                    .error(format!("unexpected character {ch:?}")));
                }
            };
            let end = base + chars.peek().map_or(code.len(), |p| p.0);
            tokens.push(Token {
                kind,
                span: Span { start, end },
            });
        }
        let end = base + code.len();
        tokens.push(Token {
            kind: Newline,
            span: Span { start: end, end },
        });
    }
    let span = Span {
        start: source.len(),
        end: source.len(),
    };
    for _ in 1..levels.len() {
        tokens.push(Token { kind: Dedent, span });
    }
    tokens.push(Token { kind: Eof, span });
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::{Kind::*, *};

    #[test]
    fn layout_ignores_comments_and_blank_lines() {
        let source = "a\r\n  b\r\n # hi\r\n\r\n    c\r\n  d\r\ne";
        let tokens: Vec<_> = lex(source).unwrap().into_iter().map(|t| t.kind).collect();
        assert_eq!(
            tokens,
            [
                Word("a"),
                Newline,
                Indent,
                Word("b"),
                Newline,
                Indent,
                Word("c"),
                Newline,
                Dedent,
                Word("d"),
                Newline,
                Dedent,
                Word("e"),
                Newline,
                Eof
            ]
        );
    }

    #[test]
    fn source_offsets_are_bytes() {
        let text = "温度 = 3\n  值 -= 2";
        let tokens = lex(text).unwrap();
        for Token { kind, span } in tokens {
            if let Word(s) | Symbol(s) | Number(s) = kind {
                assert_eq!(s, &text[span.start..span.end]);
            }
        }
    }

    #[test]
    fn rejects_invalid_layout() {
        assert!(
            lex("a\n    b\n  c")
                .unwrap_err()
                .message
                .contains("indentation")
        );
        assert!(lex("a\n\tb").unwrap_err().message.contains("tabs"));
    }
}
