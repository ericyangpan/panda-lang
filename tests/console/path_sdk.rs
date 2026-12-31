use super::Program;
use panda_lang::{Code, INPUT_LIMIT, check, project::capabilities};
use serde_json::json;

#[test]
fn path_contracts_are_pure_allocating_and_positional() {
    for name in ["stem", "with_extension", "with_name", "with_stem"] {
        let id = format!("std.path.{name}");
        let catalog = capabilities(Some(&id));
        let item = &catalog.json["symbols"][0];
        let (args, fails) = if name == "stem" {
            ("_ arg1: String", json!([]))
        } else {
            (
                "_ arg1: String, _ arg2: String",
                json!(["std.path.PathError"]),
            )
        };
        assert_eq!(item["name"], id);
        assert_eq!(item["signature"], format!("{name}({args}) -> String"));
        assert_eq!(item["fails"], fails);
        assert_eq!(item["uses"], json!([]));
        assert_eq!(item["forbids"], json!([]));
    }
    for (name, label) in [
        ("with_extension", "ext"),
        ("with_name", "name"),
        ("with_stem", "stem"),
    ] {
        let source = format!(
            r#"use std.path
  PathError
  stem
  {name}

fn rename(_ s: String) -> String
  fails PathError

  try {name}(s, stem(s))
"#
        );
        check(&source).unwrap();
        let original = format!("try {name}(s, stem(s))");
        for (call, code) in [
            ("stem(1)".to_owned(), Code::TYPE),
            ("stem(s, s)".to_owned(), Code::ARITY),
            (format!("try {name}(s)"), Code::ARITY),
            (format!("try {name}(1, s)"), Code::TYPE),
            (format!("try {name}(s, 1)"), Code::TYPE),
            (format!("try {name}(s, {label}: s)"), Code::LABEL),
        ] {
            let invalid = source.replace(&original, &call);
            assert_eq!(check(&invalid).unwrap_err().code, code, "{call}");
        }
        let invalid = source.replace("  fails PathError\n", "");
        assert_eq!(check(&invalid).unwrap_err().code, Code::PROPAGATION);
        for call in ["stem(s)".to_owned(), format!("try {name}(s, s)")] {
            let invalid = source.replace(
                &format!("\n  {original}"),
                &format!("  forbids HeapAlloc\n\n  {call}"),
            );
            assert_eq!(check(&invalid).unwrap_err().code, Code::ALLOCATION);
        }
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
fn path_renames_only_replace_one_component_on_every_host() {
    let program = Program::new(
        r#"use std.path
use std.text

fn show(_ result: Result[String, path.PathError])
  uses Console

  match result
    Ok(output) -> do print(output)
    Err(_) -> do print("invalid")

fn main()
  fails InputError, text.TextError, path.PathError
  uses Console

  for value in try text.split(try do read_stdin(), by: "|")
    do show(path.with_name(value, ".new.猫"))
    do show(path.with_stem(value, ".new.猫"))
  for bad in ["", ".", "..", "../x", "..\\x", "/x", "\\x", "x/y", "x\\y", "C:x", "x\0y"]
    match path.with_name("dir/a.txt", bad)
      Ok(wrong) -> do print(wrong)
      Err(_) -> ()
    match path.with_stem("dir/a.txt", bad)
      Ok(wrong) -> do print(wrong)
      Err(_) -> ()
  do print(try path.with_name(".env", "README"))
  do print(try path.with_stem(".env", "README"))
  do print(try path.with_stem("dir/.env.local", "é🐼"))
  discard try path.with_stem("dir/.", "ok")
"#,
    );
    let cases = [
        ("", "invalid", "invalid"),
        ("/\\", "invalid", "invalid"),
        ("a/.", "invalid", "invalid"),
        ("a\\..", "invalid", "invalid"),
        ("dir/f.txt/", "invalid", "invalid"),
        ("dir\\f.txt\\", "invalid", "invalid"),
        ("bad\0/file.md", "invalid", "invalid"),
        ("file.md\0", "invalid", "invalid"),
        ("README", ".new.猫", ".new.猫"),
        (".env", ".new.猫", ".new.猫"),
        (".env.local", ".new.猫", ".new.猫.local"),
        ("name.", ".new.猫", ".new.猫."),
        ("a..b", ".new.猫", ".new.猫.b"),
        ("..foo", ".new.猫", ".new.猫.foo"),
        ("dots.dir/f", "dots.dir/.new.猫", "dots.dir/.new.猫"),
        (".././a.tar.gz", ".././.new.猫", ".././.new.猫.gz"),
        ("C:\\🐼//é.旧", "C:\\🐼//.new.猫", "C:\\🐼//.new.猫.旧"),
    ];
    let mut input = vec![];
    let mut expected = String::new();
    for (value, name, stem) in cases {
        input.push(value);
        expected.push_str(&format!("{name}\n{stem}\n"));
    }
    expected.push_str("README\nREADME\ndir/é🐼.local\n");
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
  do size(path.with_name("猫/f.txt", block))
  do size(path.with_name("/猫/f.txt", block))
  do size(path.with_name(full, "a"))
  do size(path.with_stem("f.猫", block))
  do size(path.with_stem("/f.猫", block))
  do size(path.with_stem(full, "a"))
"#,
    );
    let block = INPUT_LIMIT - 4;
    let expected = format!(
        "{INPUT_LIMIT}\n{block}\noversized\n{INPUT_LIMIT}\n{block}\n{INPUT_LIMIT}\noversized\n\
         {INPUT_LIMIT}\noversized\n1\n{INPUT_LIMIT}\noversized\n5\n"
    );
    program.verify(b"", &expected, None);
}
