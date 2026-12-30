use super::Program;
use panda_lang::{Code, INPUT_LIMIT, check, project::capabilities};
use serde_json::json;

#[test]
fn path_contracts_are_pure_allocating_and_positional() {
    for (name, signature, fails) in [
        ("stem", "stem(_ arg1: String) -> String", json!([])),
        (
            "with_extension",
            "with_extension(_ arg1: String, _ arg2: String) -> String",
            json!(["std.path.PathError"]),
        ),
    ] {
        let id = format!("std.path.{name}");
        let catalog = capabilities(Some(&id));
        let item = &catalog.json["symbols"][0];
        assert_eq!(item["name"], id);
        assert_eq!(item["signature"], signature);
        assert_eq!(item["fails"], fails);
        assert_eq!(item["uses"], json!([]));
        assert_eq!(item["forbids"], json!([]));
    }
    let source = r#"use std.path
  PathError
  stem
  with_extension

fn rename(_ s: String) -> String
  fails PathError

  try with_extension(s, stem(s))
"#;
    check(source).unwrap();
    for (call, code) in [
        ("stem(1)", Code::TYPE),
        ("stem(s, s)", Code::ARITY),
        ("try with_extension(s)", Code::ARITY),
        ("try with_extension(s, 1)", Code::TYPE),
        ("try with_extension(s, ext: s)", Code::LABEL),
    ] {
        let invalid = source.replace("try with_extension(s, stem(s))", call);
        assert_eq!(check(&invalid).unwrap_err().code, code, "{call}");
    }
    let invalid = source.replace("  fails PathError\n", "");
    assert_eq!(check(&invalid).unwrap_err().code, Code::PROPAGATION);
    for call in ["stem(s)", "try with_extension(s, s)"] {
        let invalid = source.replace(
            "\n  try with_extension(s, stem(s))",
            &format!("  forbids HeapAlloc\n\n  {call}"),
        );
        assert_eq!(check(&invalid).unwrap_err().code, Code::ALLOCATION);
    }
}

#[test]
fn path_stems_and_extensions_preserve_lexical_prefixes_on_every_host() {
    let program = Program::new(
        r#"use std.path
use std.text

fn main()
  fails InputError, text.TextError, path.PathError
  uses Console

  for value in try text.split(try do read_stdin(), by: "|")
    do print(path.stem(value))
    do print(path.extension(value))
    for ext in ["", "新"]
      match path.with_extension(value, ext)
        Ok(edited) -> do print(edited)
        Err(_) -> do print("invalid")
  for bad in [".", ".txt", "tar.gz", "a/b", "a\\b", "x\0y"]
    match path.with_extension("ok.txt", bad)
      Ok(wrong) -> do print(wrong)
      Err(_) -> ()
  for value in ["...", "..foo", "...foo", "dir/...", "dir\\..foo"]
    match path.with_extension(value, "")
      Ok(wrong) -> do print(wrong)
      Err(_) -> ()
    do print(try path.with_extension(value, "新"))
  do print(try path.with_extension("....", ""))
  do print(try path.with_extension("dir/file", "é🐼"))
  discard try path.with_extension("dir/..", "txt")
"#,
    );
    let cases = [
        ("", "", "", None),
        ("/\\", "", "", None),
        ("a/.", ".", "", None),
        ("a\\..", "..", "", None),
        ("dir/f.txt/\\", "f", "txt", None),
        ("bad\0/file.md", "file", "md", None),
        ("file.md\0", "file", "md\0", None),
        ("README", "README", "", Some("README")),
        (".env", ".env", "", Some(".env")),
        (".env.local", ".env", "local", Some(".env")),
        ("name.", "name", "", Some("name")),
        ("a..b", "a.", "b", Some("a.")),
        ("dots.dir/file", "file", "", Some("dots.dir/file")),
        (".././a.tar.gz", "a.tar", "gz", Some(".././a.tar")),
        ("C:\\🐼//é.旧", "é", "旧", Some("C:\\🐼//é")),
    ];
    let mut input = vec![];
    let mut expected = String::new();
    for (value, stem, extension, base) in cases {
        input.push(value);
        expected.push_str(&format!("{stem}\n{extension}\n"));
        if let Some(base) = base {
            expected.push_str(&format!("{base}\n{base}.新\n"));
        } else {
            expected.push_str("invalid\ninvalid\n");
        }
    }
    expected.push_str("...新\n..新\n...新\ndir/...新\ndir\\..新\n...\ndir/file.é🐼\n");
    program.verify(
        input.join("|").as_bytes(),
        &expected,
        Some("std.path.PathError"),
    );
}

#[test]
fn path_extension_limits_count_utf8_result_bytes_on_every_host() {
    let program = Program::new(
        r#"use std.path
use std.text

fn size(_ result: Result[String, path.PathError])
  uses Console

  match result
    Ok(output) -> do print(output.bytes().length())
    Err(_) -> do print("oversized")

fn main()
  fails text.TextError, path.PathError
  uses Console

  let block = try text.repeat("🐼", times: 4194303)
  let full = try path.with_extension(block, "新")
  do print(full.bytes().length())
  do print(path.stem(full).bytes().length())
  do size(path.with_extension(full, "🐼"))
  do size(path.with_extension(full, "新"))
  do size(path.with_extension(full, ""))
  do size(path.with_extension("猫", block))
  do size(path.with_extension("/猫", block))
"#,
    );
    let block = INPUT_LIMIT - 4;
    let expected = format!(
        "{INPUT_LIMIT}\n{block}\noversized\n{INPUT_LIMIT}\n{block}\n{INPUT_LIMIT}\noversized\n"
    );
    program.verify(b"", &expected, None);
}
