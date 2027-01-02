//! Canonical layout preserves significant line breaks and indentation.
//! Continuations may change layout but never the value of a literal.
mod layout;
use crate::{
    Span,
    diagnostic::Result,
    lexer::{Kind, Kind::*, Token, lex, literal, unquote},
};

fn ends_operand(kind: Option<Kind<'_>>) -> bool {
    match kind {
        Some(Word(
            "if" | "while" | "for" | "in" | "match" | "fail" | "do" | "try" | "take" | "break"
            | "mut" | "discard" | "let" | "const" | "and" | "or",
        )) => false,
        Some(Word(_) | Number(_) | Quoted(_) | Json(_) | Symbol(")" | "]" | "@")) => true,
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

/// Multiline lists have a trailing comma. Ignore only the optional final
/// separator, never a comma between two values or an empty first argument.
fn significant<'s>(tokens: &[Token<'s>]) -> impl Iterator<Item = Kind<'s>> {
    tokens.iter().enumerate().filter_map(|(i, t)| {
        let trailing = t.kind == Symbol(",")
            && i > 0
            && !matches!(tokens[i - 1].kind, Symbol("(" | "[" | ","))
            && matches!(tokens.get(i + 1).map(|t| t.kind), Some(Symbol(")" | "]")));
        (!trailing).then_some(t.kind)
    })
}

fn same(before: Kind<'_>, after: Kind<'_>) -> bool {
    match (before, after) {
        (Quoted(a), Quoted(b)) => unquote(a) == unquote(b),
        (Json(a), Json(b)) => literal::pieces(a).eq(literal::pieces(b)),
        _ => before == after,
    }
}

pub(crate) fn same_tokens(before: &[Token<'_>], after: &[Token<'_>]) -> bool {
    let mut emitted = significant(after);
    significant(before).all(|a| emitted.next().is_some_and(|b| same(a, b)))
        && emitted.next().is_none()
}

fn comments(gap: &str, levels: &[usize], result: &mut String) {
    let mut blank = false;
    for line in gap.lines() {
        if line.trim().is_empty() {
            blank = !result.is_empty();
            continue;
        }
        if blank {
            result.push('\n');
            blank = false;
        }
        let text = line.trim_start();
        let margin = line.len() - text.len();
        let depth = levels.iter().skip(1).filter(|&&n| n <= margin).count();
        let deeper = margin > *levels.last().unwrap();
        result.push_str(&"  ".repeat(depth + usize::from(deeper)));
        result.push_str(text.trim_end());
        result.push('\n');
    }
    if blank && gap.ends_with('\n') {
        result.push('\n');
    }
}

pub(crate) fn format(text: &str) -> Result<String> {
    let tokens = lex(text)?;
    let mut result = String::new();
    let mut levels = vec![0];
    let mut previous = 0;
    for logical in tokens.split(|t| t.kind == Newline) {
        let first = logical.partition_point(|t| matches!(t.kind, Indent | Dedent));
        let line = &logical[first..];
        let Some(head) = line.first().filter(|t| t.kind != Eof) else {
            continue;
        };
        let start = text[..head.span.start].rfind('\n').map_or(0, |i| i + 1);
        comments(&text[previous..start], &levels, &mut result);
        for t in &logical[..first] {
            if t.kind == Indent {
                levels.push(t.span.end - t.span.start);
            } else {
                levels.pop();
            }
        }
        let end = line.last().unwrap().span.end;
        let rest = text[end..].split_inclusive('\n').next().unwrap_or_default();
        previous = end + rest.len();
        layout::line(text, line, levels.len() - 1, &mut result);
        let comment = rest.trim();
        if !comment.is_empty() {
            result.push_str("  ");
            result.push_str(comment);
        }
        result.push('\n');
    }
    comments(&text[previous..], &levels, &mut result);
    if result.ends_with("\n\n") {
        result.pop();
    }
    // Diagnostics for generated text have no offsets in the original file.
    let after = lex(&result).map_err(|error| {
        Span { start: 0, end: 0 }.error(format!("invalid formatter output: {}", error.message))
    })?;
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
    fn required_labels_wrap_at_the_same_depth_as_default_parameters() {
        let source = "fn download(from source:String,to target:String,*,port:Int=443,timeout:Int=2*15,secure:Bool=true)=>()\nfn main()\n  download(\"A\",to:\"B\",secure:false)\n";
        let expected = r#"fn download(
  from source: String,
  to target: String,
  *,
  port: Int = 443,
  timeout: Int = 2 * 15,
  secure: Bool = true,
) => ()
fn main()
  download("A", to: "B", secure: false)
"#;
        assert_eq!(format(source).unwrap(), expected);
        assert_eq!(format(expected).unwrap(), expected);
        crate::check(expected).unwrap();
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

#[cfg(test)]
mod wrapping {
    use super::{format, layout::WIDTH};
    use unicode_width::UnicodeWidthStr;

    fn round_trip(source: &str) -> String {
        let pretty = format(source).unwrap();
        assert_eq!(format(&pretty).unwrap(), pretty);
        for line in pretty.lines() {
            assert!(line.width() <= WIDTH, "{} columns: {line}", line.width());
        }
        assert_eq!(
            crate::compile(source).unwrap(),
            crate::compile(&pretty).unwrap()
        );
        pretty
    }

    #[test]
    fn wrapping_a_full_logical_line_keeps_it_in_budget() {
        let source = format!("fn main()\n  let values = [{}]\n", ["1"; 126].join(", "));
        let pretty = round_trip(&source);
        assert!(pretty.ends_with("    1,\n  ]\n"));
        let over = source.replace("[1,", "[1, 2,");
        assert!(format(&over).unwrap_err().message.contains("256 tokens"));
    }

    #[test]
    fn wrapped_result_type_accepts_its_layout_comma() {
        let source = include_str!("../examples/0.2/readings.panda").replace(
            "ReadingError",
            "ReadingErrorForAnInstrumentWithMultipleIndependentCalibrationModes",
        );
        assert!(round_trip(&source).contains(" | Overflow,\n])"));
    }

    #[test]
    fn calls_break_one_argument_per_line_and_keep_nested_values() {
        let source = r#"type Launch
  title: String
  width: Int
  height: Int
  min_width: Int
  min_height: Int

fn main()
  let window = Launch(title: "Document viewer", width: 1140, height: 800, min_width: 600, min_height: 440)
"#;
        let pretty = round_trip(source);
        assert!(pretty.ends_with("  let window = Launch(\n    title: \"Document viewer\",\n    width: 1140,\n    height: 800,\n    min_width: 600,\n    min_height: 440,\n  )\n"), "{pretty}");
    }

    #[test]
    fn multiline_comments_survive_with_their_arguments() {
        let source = "fn main()\r\n    let values = [\r\n        1, # first\r\n        # second\r\n        2,\r\n    ] # end\r\n";
        let pretty = round_trip(source);
        assert_eq!(
            pretty,
            "fn main()\n  let values = [\n    1,  # first\n    # second\n    2,\n  ]  # end\n"
        );
    }

    #[test]
    fn string_wrapping_uses_columns_and_preserves_content() {
        let head = "fn main()\n  uses Console\n\n  do print(";
        let plain = format!("{head}\"{}\")\n", "x".repeat(86));
        assert_eq!(round_trip(&plain), plain);
        for body in [
            "x".repeat(87),
            "熊猫".repeat(50),
            "🧑‍💻".repeat(80),
            "e\u{301}".repeat(150),
            r#"a\\b\"c\n\t\r\0# "#.repeat(18),
            r#"{\"scheme\":\"https\",\"host\":\"chat.example.org\",\"port\":443,\"credentials\":false,\"user_initiated\":true,\"new_window\":false}"#.into(),
            " ".repeat(330),
        ] {
            let pretty = round_trip(&format!("{head}\"{body}\")\n"));
            assert!(pretty.contains("\" \\\n    \""), "{pretty}");
            assert!(!pretty.contains("\n    \"\u{301}"));
        }
    }

    #[test]
    fn json_layout_preserves_order_numeric_spelling_escapes_and_string_whitespace() {
        let source = r##"fn main()
  uses Console

  do print(json { "name":" x # 🐼 \uD83D\uDC3C  ", "numbers" : [ -0, 4.4300e+02, 12345678901234567890123456789 ], "inner":{"bool":true, "none":null}})
  do print(json [ { "x":1 }, { "y":2 } ])
"##;
        let pretty = round_trip(source);
        assert!(pretty.contains("json {\n    \"name\""));
        assert!(pretty.contains("json [{\"x\": 1}, {\"y\": 2}]"));
        let mut out = vec![];
        crate::execute(&crate::compile(&pretty).unwrap(), &mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            concat!(
                r##"{"name":" x # 🐼 \uD83D\uDC3C  ","numbers":[-0,4.4300e+02,12345678901234567890123456789],"inner":{"bool":true,"none":null}}"##,
                "\n[{\"x\":1},{\"y\":2}]\n"
            )
        );
    }

    #[test]
    fn reject_invalid_json_at_compile_time_and_keep_json_as_a_name() {
        for wire in [
            r#"{"a":1,"\u0061":2}"#,
            r#"{"a":"\ud800"}"#,
            "[1,]",
            "[012]",
            r#"{"a":true # invalid}"#,
            r#"{"x":1e}"#,
            r#"{"unterminated":"#,
            "[[null]",
        ] {
            let file = format!("fn main()\n  let value = json {wire}\n");
            let err = crate::parse(&file).unwrap_err();
            assert!(err.message.contains("invalid JSON literal"), "{err:?}");
            assert!(file.is_char_boundary(err.span.start));
        }
        let generic =
            "fn json[T](value: T) -> T\n  value\n\nfn main()\n  let item = json[Int](4)\n";
        assert_eq!(round_trip(generic), generic);
        assert_eq!(round_trip(&generic.replace("json[", "json [\n  ")), generic);
        assert_eq!(
            format("let value = json [pkg.Item](item)\n").unwrap(),
            "let value = json[pkg.Item](item)\n"
        );
    }
}
