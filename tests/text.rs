use panda_lang::{Code, check, compile_with_profile, execute_profiled};

#[test]
fn strings_preserve_content_and_ownership_through_values() {
    let source = r#"type Message
  text: String

fn choose(_ first: String, _ second: String) -> String
  if first.contains?("🐼")
    first
  else
    second

fn replace(mut _ text: String)
  text = "new"

fn run()
  uses Console

  mut line = "🐼 #你好\n\t\r\0\"\\"
  let saved = Message(text: choose(line, "wrong"))
  replace(mut line)
  do print(saved.text)
  do print(line)
  if saved.text == "🐼 #你好\n\t\r\0\"\\"
    do print("")
  if "é" == "é"
    do print("incorrect implicit normalization")
  if "👩‍💻".contains?("‍")
    do print(123)
  if "".contains?("")
    do print("empty")
  if "ab".contains?("abc")
    do print("past end")
  if "aaab".contains?("aab")
    do print("overlap")

fn main()
  uses Console

  do run()"#;
    let bytes = compile_with_profile(source, true).unwrap();
    let mut out = vec![];
    let counts = execute_profiled(&bytes, &mut out).unwrap();
    assert_eq!(
        out,
        "🐼 #你好\n\t\r\0\"\\\nnew\n\n123\nempty\noverlap\n".as_bytes()
    );
    assert_eq!(counts["liveBlocks"], 0);
    assert_eq!(counts["allocations"], 0);
}

#[test]
fn string_diagnostics_point_at_original_bytes() {
    for (literal, bad) in [
        (r#""熊\q""#, r"\q"),
        (r#""a\🐼""#, r"\🐼"),
        (r#""ends\"#, "\\"),
        (r#""not closed"#, "\"not closed"),
    ] {
        let source = format!("fn example() -> String\n  {literal}\n");
        let err = check(&source).unwrap_err();
        assert_eq!(err.code, Code::SYNTAX);
        assert_eq!(&source[err.span.start..err.span.end], bad);
    }
    for (body, code) in [
        (r#""abc".length()"#, Code::UNKNOWN),
        (r#""abc".contains?(1)"#, Code::TYPE),
        (r#""abc" == 0"#, Code::TYPE),
        (r#"print("x")"#, Code::MARKER),
        (r#"do print("x")"#, Code::EFFECT),
    ] {
        assert_eq!(check(&format!("fn f()\n  {body}")).unwrap_err().code, code);
    }
}
