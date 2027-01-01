//! Canonical layout for Panda's line-oriented syntax. The formatter keeps
//! comment text and verifies that the entire token stream survives, including
//! indentation changes and every line boundary significant to the parser.
use crate::{
    Span,
    diagnostic::Result,
    lexer::{Kind, Kind::*, Token, lex},
};

fn ends_operand(kind: Option<Kind<'_>>) -> bool {
    match kind {
        Some(Word(
            "if" | "while" | "for" | "in" | "match" | "fail" | "do" | "try" | "take" | "break"
            | "mut" | "discard" | "let" | "const" | "and" | "or",
        )) => false,
        Some(Word(_) | Number(_) | Quoted(_) | Symbol(")" | "]" | "@")) => true,
        _ => false,
    }
}

fn space(left: Option<Kind<'_>>, right: Kind<'_>, unary: bool) -> bool {
    if left.is_none() || unary {
        return false;
    }
    match (left.unwrap(), right) {
        (Symbol("(" | "[" | "." | ".." | "..=" | "@"), _)
        | (_, Symbol(")" | "]" | ":" | "," | "." | ".." | "..=")) => false,
        (Word(_), Symbol("[")) => !ends_operand(left),
        (_, Symbol("(")) => !ends_operand(left),
        _ => true,
    }
}

pub(crate) fn same_tokens(before: &[Token<'_>], after: &[Token<'_>]) -> bool {
    before
        .iter()
        .map(|t| t.kind)
        .eq(after.iter().map(|t| t.kind))
}

pub(crate) fn format(text: &str) -> Result<String> {
    let tokens = lex(text)?;
    let mut cursor = 0;
    let mut result = String::new();
    let mut blank = false;
    let mut levels = vec![0];
    for line in text.lines() {
        let (code, comment) = crate::lexer::split_comment(line);
        if code.trim().is_empty() && comment.is_none() {
            blank = !result.is_empty();
            continue;
        }
        if blank {
            result.push('\n');
            blank = false;
        }
        if !code.trim().is_empty() {
            while matches!(tokens[cursor].kind, Indent | Dedent) {
                let token = tokens[cursor];
                if token.kind == Indent {
                    levels.push(token.span.end - token.span.start);
                } else {
                    levels.pop();
                }
                cursor += 1;
            }
            result.push_str(&"  ".repeat(levels.len() - 1));
            let mut previous = None;
            let mut unary = false;
            while tokens[cursor].kind != Newline {
                let kind = tokens[cursor].kind;
                let (Word(word) | Symbol(word) | Number(word) | Quoted(word)) = kind else {
                    unreachable!()
                };
                if space(previous, kind, unary) {
                    result.push(' ');
                }
                unary = kind == Symbol("-") && !ends_operand(previous);
                result.push_str(word);
                previous = Some(kind);
                cursor += 1;
            }
            cursor += 1;
            if comment.is_some() {
                result.push_str("  ");
            }
        } else {
            // A comment just before a new suite often precedes its Indent.
            let depth = levels.iter().skip(1).filter(|&&n| n <= code.len()).count();
            let deeper = code.len() > *levels.last().unwrap();
            result.push_str(&"  ".repeat(depth + usize::from(deeper)));
        }
        if let Some(comment) = comment {
            result.push('#');
            result.push_str(comment.trim_end());
        }
        result.push('\n');
    }
    let after = lex(&result)?;
    if !same_tokens(&tokens, &after) {
        return Err(Span { start: 0, end: 0 }.error("formatting would change significant tokens"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::format;

    #[test]
    fn comment_markers_and_escaped_quotes_are_data_in_strings() {
        let input = "do  print( \"a\\\" # tag 🐼\" ) # keep\n";
        let expected = "do print(\"a\\\" # tag 🐼\")  # keep\n";
        assert_eq!(format(input).unwrap(), expected);
        assert_eq!(format(expected).unwrap(), expected);
    }

    #[test]
    fn preserves_layout_signs_suffixes_and_comments() {
        let src = "\r\n# 🐼\r\nfn  negate( n:Int )->Int  \r\n    # edge\r\n    fails Overflow\r\n    try ( n- -1 ) # checked\r\n\r\n\r\nx = [ 1,-2,3 ]\r\nv = x . view( 0 .. 2 )";
        let expected = "# 🐼\nfn negate(n: Int) -> Int\n  # edge\n  fails Overflow\n  try (n - -1)  # checked\n\nx = [1, -2, 3]\nv = x.view(0..2)\n";
        assert_eq!(format(src).unwrap(), expected);
        assert_eq!(format(expected).unwrap(), expected);
        assert_eq!(
            format("mut x=Buffer(3,-1)\nx.fill!(-2)\nif x.length()==3\n    do print( -5 )")
                .unwrap(),
            "mut x = Buffer(3, -1)\nx.fill!(-2)\nif x.length() == 3\n  do print(-5)\n"
        );
    }
}
