use std::fmt;

use crate::{Span, diagnostic::Result};
use unicode_ident::{is_xid_continue, is_xid_start};

#[cfg(test)]
mod layout_tests;
pub(crate) mod literal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'s> {
    Word(&'s str),
    Number(&'s str),
    Quoted(&'s str),
    Json(&'s str),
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
            Self::Json(_) => write!(f, "a JSON literal"),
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

pub(crate) const LINE_COMMENT: char = '#';
pub(crate) const STRING_DELIMITER: char = '"';
pub(crate) const WORD_SUFFIXES: &[char] = &['?', '!'];
pub(crate) const SYMBOLS: &str = "|$@()[],:+-*/%<>=.";
pub(crate) const COMPOUND_SYMBOLS: &[&str] = &[
    "..=", "..", "//", "->", "=>", "|>", "-=", "+=", "*=", "==", "<=", ">=",
];

pub(crate) const ESCAPES: &[(char, char)] = &[
    ('"', '"'),
    ('\\', '\\'),
    ('n', '\n'),
    ('t', '\t'),
    ('r', '\r'),
    ('0', '\0'),
];

pub(crate) fn inequality_error(start: usize) -> crate::Diagnostic {
    Span {
        start,
        end: start + 2,
    }
    .error("unknown operator '!='. For values that support equality, write '(a == b) == false'")
    .field("actual", "!=")
}

pub(crate) fn logical_error(start: usize, actual: &str, expected: &str) -> crate::Diagnostic {
    Span {
        start,
        end: start + actual.len(),
    }
    .error(format!(
        "unknown operator '{actual}'. For Bool operands use '{expected}'"
    ))
    .field("actual", actual)
    .field("expected", expected)
}

/// '#' begins a comment only between tokens. Keep the literal spelling
/// (including escapes) in the lexer so formatting never rewrites data.
pub(crate) fn split_comment(line: &str) -> (&str, Option<&str>) {
    let mut quoted = false;
    let mut chars = line.char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            STRING_DELIMITER => quoted = !quoted,
            '\\' if quoted => {
                chars.next();
            }
            LINE_COMMENT if !quoted => return (&line[..i], Some(&line[i + 1..])),
            _ => {}
        }
    }
    (line, None)
}

fn escape(ch: char) -> Option<char> {
    ESCAPES
        .iter()
        .find(|(key, _)| ch == *key)
        .map(|&(_, value)| value)
}

pub(crate) fn unquote(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len() - 2);
    let mut chars = quoted_parts(raw).flat_map(str::chars);
    while let Some(ch) = chars.next() {
        text.push(if ch == '\\' {
            chars.next().and_then(escape).expect("validated escape")
        } else {
            ch
        });
    }
    text
}

/// An explicit backslash between quoted segments joins them at compile time.
/// Indentation is outside the quotes, so even leading spaces are unambiguous.
pub(crate) fn quoted_parts(raw: &str) -> impl Iterator<Item = &str> {
    raw.lines().map(|line| {
        let line = line.trim_start_matches(' ');
        let end = line.rfind('"').expect("validated string");
        &line[1..end]
    })
}

fn quoted_end(source: &str, mut start: usize, mut end: usize) -> Result<usize> {
    loop {
        let mut chars = source[start + 1..end].char_indices();
        let stop = loop {
            let Some((i, ch)) = chars.next() else {
                return Err(Span { start, end }.error("unterminated string literal"));
            };
            let at = start + 1 + i;
            if ch == STRING_DELIMITER {
                break at + 1;
            }
            if ch == '\\' {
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
            } else if ch.is_ascii_control() {
                return Err(Span {
                    start: at,
                    end: at + 1,
                }
                .error("escape control characters in a string"));
            }
        };
        if source[stop..end].trim_start_matches(' ') != "\\" {
            return Ok(stop);
        }
        let rest = source[end..].trim_start_matches(' ');
        let next = rest
            .strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix('\n'));
        let Some(next) = next
            .map(|s| s.trim_start_matches(' '))
            .filter(|s| s.starts_with('"'))
        else {
            return Err(Span {
                start: end - 1,
                end,
            }
            .error("expected another quoted string on the next line"));
        };
        start = source.len() - next.len();
        end = start + line(source, start).0.len();
    }
}

fn line(source: &str, offset: usize) -> (&str, usize) {
    let raw = source[offset..]
        .split_inclusive('\n')
        .next()
        .unwrap_or_default();
    let content = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    (
        split_comment(content).0.trim_end_matches(' '),
        offset + raw.len(),
    )
}

pub fn lex(source: &str) -> Result<Vec<Token<'_>>> {
    tokenize(source, false)
}

// Raw lexing reports the first invalid scalar, as does the Panda frontend.
// The parser can instead explain a complete unsupported operator.
pub(crate) fn lex_for_parser(source: &str) -> Result<Vec<Token<'_>>> {
    tokenize(source, true)
}

fn tokenize(source: &str, explain_operators: bool) -> Result<Vec<Token<'_>>> {
    use Kind::*;
    let mut tokens = Vec::new();
    let mut levels = vec![0];
    let mut offset = 0;
    let mut nesting = 0usize;
    let mut count = 0;
    while offset < source.len() {
        let mut base = offset;
        let mut code;
        (code, offset) = line(source, base);
        if code.is_empty() {
            continue;
        }
        let indent = code.len() - code.trim_start_matches(' ').len();
        let margin = Span {
            start: base,
            end: base + indent,
        };
        if count == 0 {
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
        }

        let mut chars = code.char_indices().peekable();
        while let Some((i, ch)) = chars.next() {
            let start = base + i;
            // A layout comma before a closing delimiter must not use up the
            // last token in a statement that was valid before formatting.
            if matches!(ch, ')' | ']') && matches!(tokens.last().map(|t| t.kind), Some(Symbol(",")))
            {
                count -= 1;
            }
            // Also bound left-associative trees that do not increase parser recursion.
            if count >= 256 && ch != ' ' {
                return Err(Span {
                    start,
                    end: start + ch.len_utf8(),
                }
                .error("line exceeds 256 tokens"));
            }
            let kind = match ch {
                ' ' => continue,
                STRING_DELIMITER => {
                    let end = quoted_end(source, start, base + code.len())?;
                    if end > base + code.len() {
                        base = end;
                        (code, offset) = line(source, base);
                        chars = code.char_indices().peekable();
                    } else {
                        while chars.next_if(|(i, _)| base + i < end).is_some() {}
                    }
                    Quoted(&source[start..end])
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
                    chars.next_if(|(_, c)| WORD_SUFFIXES.contains(c));
                    let name = &code[i..chars.peek().map_or(code.len(), |p| p.0)];
                    if let Some((index, c)) = crate::identifier::ignorable(name) {
                        return Err(invisible(start + index, c));
                    }
                    let tail = &code[start + name.len() - base..];
                    let body = tail.trim_start_matches(' ');
                    let at = base + code.len() - body.len();
                    // Keep json.decode and generic calls such as json [pkg.Type](...).
                    if name == "json"
                        && (body.starts_with('{')
                            || (body.starts_with('[')
                                && tail.len() != body.len()
                                && literal::array_start(&source[at + 1..])))
                    {
                        let len = crate::json::literal_len(&source[at..]).map_err(|i| {
                            let start = at + i;
                            let end =
                                start + source[start..].chars().next().map_or(0, char::len_utf8);
                            Span { start, end }.error("invalid JSON literal")
                        })?;
                        let end = at + len;
                        if end > base + code.len() {
                            base = end;
                            (code, offset) = line(source, base);
                            chars = code.char_indices().peekable();
                        } else {
                            while chars.next_if(|(i, _)| base + i < end).is_some() {}
                        }
                        Json(&source[at..end])
                    } else {
                        Word(name)
                    }
                }
                '!' if explain_operators && code[i..].starts_with("!=") => {
                    return Err(inequality_error(start));
                }
                '&' if explain_operators && code[i..].starts_with("&&") => {
                    return Err(logical_error(start, "&&", "and"));
                }
                c if SYMBOLS.contains(c) => {
                    // Longest spelling first, e.g. "..=" before "..".
                    if let Some(symbol) =
                        COMPOUND_SYMBOLS.iter().find(|s| code[i..].starts_with(**s))
                    {
                        chars.nth(symbol.len() - 2);
                        Symbol(&code[i..i + symbol.len()])
                    } else {
                        Symbol(&code[i..i + 1])
                    }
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
            match kind {
                Symbol("(" | "[") => nesting += 1,
                Symbol(")" | "]") => nesting = nesting.saturating_sub(1),
                _ => {}
            }
            count += 1;
            tokens.push(Token {
                kind,
                span: Span { start, end },
            });
        }
        if nesting != 0
            || matches!(
                tokens.last().map(|t| t.kind),
                Some(Word("and" | "or") | Symbol(","))
            )
        {
            continue;
        }
        count = 0;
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
    if count != 0 {
        tokens.push(Token {
            kind: Newline,
            span,
        });
    }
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
    fn exported_symbols_and_escapes_round_trip() {
        for symbol in SYMBOLS
            .split_terminator("")
            .filter(|s| !s.is_empty())
            .chain(COMPOUND_SYMBOLS.iter().copied())
        {
            assert!(symbol.is_ascii());
            assert_eq!(lex(symbol).unwrap()[0].kind, Symbol(symbol));
        }
        for &(key, value) in ESCAPES {
            let quoted = format!("\"\\{key}\"");
            assert_eq!(lex(&quoted).unwrap()[0].kind, Quoted(&quoted));
            assert_eq!(unquote(&quoted), value.to_string());
        }
    }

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
