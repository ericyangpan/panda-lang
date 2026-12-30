use std::fmt;

use crate::{Span, diagnostic::Result};
use unicode_ident::{is_xid_continue, is_xid_start};

#[cfg(test)]
mod frontend_tests;
#[cfg(test)]
mod layout_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'s> {
    Word(&'s str),
    Number(&'s str),
    Quoted(&'s str),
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
            Self::Quoted(_) => write!(f, "a string literal"),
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

/// '#' begins a comment only between tokens. Keep the literal spelling
/// (including escapes) in the lexer so formatting never rewrites data.
pub(crate) fn split_comment(line: &str) -> (&str, Option<&str>) {
    let mut quoted = false;
    let mut chars = line.char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '"' => quoted = !quoted,
            '\\' if quoted => {
                chars.next();
            }
            '#' if !quoted => return (&line[..i], Some(&line[i + 1..])),
            _ => {}
        }
    }
    (line, None)
}

fn escape(ch: char) -> Option<char> {
    Some(match ch {
        '"' | '\\' => ch,
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        '0' => '\0',
        _ => return None,
    })
}

pub(crate) fn unquote(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len() - 2);
    let mut chars = raw[1..raw.len() - 1].chars();
    while let Some(ch) = chars.next() {
        text.push(if ch == '\\' {
            chars.next().and_then(escape).expect("validated escape")
        } else {
            ch
        });
    }
    text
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
        let code = split_comment(line).0.trim_end_matches(' ');
        if code.is_empty() {
            continue;
        }
        let indent = code.len() - code.trim_start_matches(' ').len();
        let margin = Span {
            start: base,
            end: base + indent,
        };
        if indent > *levels.last().unwrap() {
            if levels.len() > 65 {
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
                '"' => {
                    let end = loop {
                        match chars.next() {
                            Some((i, '"')) => break i + 1,
                            Some((i, '\\')) => {
                                let at = base + i;
                                let Some((_, c)) = chars.next() else {
                                    return Err(Span {
                                        start: at,
                                        end: at + 1,
                                    }
                                    .error("incomplete string escape"));
                                };
                                if escape(c).is_none() {
                                    return Err(Span {
                                        start: at,
                                        end: at + 1 + c.len_utf8(),
                                    }
                                    .error("unknown string escape"));
                                }
                            }
                            Some((i, c)) if c.is_ascii_control() => {
                                return Err(Span {
                                    start: base + i,
                                    end: base + i + 1,
                                }
                                .error("escape control characters in a string"));
                            }
                            Some(_) => {}
                            None => {
                                return Err(Span {
                                    start,
                                    end: base + code.len(),
                                }
                                .error("unterminated string literal"));
                            }
                        }
                    };
                    Quoted(&code[i..end])
                }
                '\t' => {
                    return Err(Span {
                        start,
                        end: start + 1,
                    }
                    .error("use spaces instead of tabs"));
                }
                '0'..='9' => {
                    while chars.next_if(|(_, c)| c.is_ascii_digit()).is_some() {}
                    // A decimal point must precede a digit. Preserve 0..2 and 1.method().
                    if let Some(&(dot, '.')) = chars.peek()
                        && code.as_bytes().get(dot + 1).is_some_and(u8::is_ascii_digit)
                    {
                        chars.next();
                        while chars.next_if(|(_, c)| c.is_ascii_digit()).is_some() {}
                    }
                    if chars.next_if(|(_, c)| matches!(c, 'e' | 'E')).is_some() {
                        chars.next_if(|(_, c)| matches!(c, '+' | '-'));
                        if chars.next_if(|(_, c)| c.is_ascii_digit()).is_none() {
                            return Err(Span {
                                start,
                                end: base + chars.peek().map_or(code.len(), |p| p.0),
                            }
                            .error("expected exponent digits"));
                        }
                        while chars.next_if(|(_, c)| c.is_ascii_digit()).is_some() {}
                    }
                    chars.next_if(|(_, c)| *c == 'd');
                    Number(&code[i..chars.peek().map_or(code.len(), |p| p.0)])
                }
                c if c == '_' || is_xid_start(c) => {
                    while chars.next_if(|(_, c)| is_xid_continue(*c)).is_some() {}
                    chars.next_if(|(_, c)| matches!(c, '?' | '!'));
                    let name = &code[i..chars.peek().map_or(code.len(), |p| p.0)];
                    if let Some((index, c)) = crate::identifier::ignorable(name) {
                        return Err(invisible(start + index, c));
                    }
                    Word(name)
                }
                '|' | '$' | '@' | '(' | ')' | '[' | ']' | ',' | ':' | '+' | '-' | '*' | '/'
                | '%' | '<' | '>' | '=' | '.' => {
                    chars.next_if(|(_, c)| {
                        matches!(
                            (ch, *c),
                            ('.', '.')
                                | ('/', '/')
                                | ('-' | '=' | '|', '>')
                                | ('-' | '+' | '*' | '=', '=')
                                | ('<' | '>', '=')
                        )
                    });
                    if ch == '.' && code[i..].starts_with("..=") {
                        chars.next();
                    }
                    Symbol(&code[i..chars.peek().map_or(code.len(), |p| p.0)])
                }
                _ => {
                    if crate::identifier::ignorable(&code[i..i + ch.len_utf8()]).is_some() {
                        return Err(invisible(start, ch));
                    }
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

fn invisible(start: usize, c: char) -> crate::Diagnostic {
    Span {
        start,
        end: start + c.len_utf8(),
    }
    .error(format!(
        "default-ignorable character U+{:04X} is not allowed in identifiers",
        c as u32
    ))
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
