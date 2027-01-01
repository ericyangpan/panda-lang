//! Exercise the public language server over its actual stdio transport.
use super::*;
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn file_uri(path: &Path) -> String {
    let path = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace('%', "%25")
        .replace(' ', "%20");
    #[cfg(windows)]
    let path = format!("/{}", path.trim_start_matches("//?/"));
    format!("file://{path}")
}

fn session(messages: Vec<Value>) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_panda"))
        .args(["lsp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stream = child.stdin.take().unwrap();
    let input = std::thread::spawn(move || {
        for mut msg in [
            json!({"id":"init","method":"initialize","params":{
                "processId":null,"rootUri":null,"capabilities":{}
            }}),
            json!({"method":"initialized","params":{}}),
        ]
        .into_iter()
        .chain(messages)
        .chain([
            json!({"id":99,"method":"shutdown"}),
            json!({"method":"exit"}),
        ]) {
            msg["jsonrpc"] = json!("2.0");
            let body = msg.to_string();
            write!(stream,"Content-Length: {}\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}",body.len(),body).unwrap();
        }
    });
    let output = child.wait_with_output().unwrap();
    input.join().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let mut bytes = &output.stdout[..];
    let mut replies = vec![];
    while !bytes.is_empty() {
        let (header, rest) = std::str::from_utf8(bytes)
            .unwrap()
            .split_once("\r\n\r\n")
            .unwrap();
        let len: usize = header
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse()
            .unwrap();
        let (msg, next) = rest.as_bytes().split_at(len);
        let msg: Value = serde_json::from_slice(msg).unwrap();
        assert_eq!(msg["jsonrpc"], "2.0");
        replies.push(msg);
        bytes = next;
    }
    assert_eq!(replies[0]["id"], "init");
    assert_eq!(replies.last().unwrap()["id"], 99);
    replies
}

fn open(uri: &str, text: &str) -> Value {
    json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"panda","version":1,"text":text}}})
}
fn ask(id: i32, method: &str, uri: &str, line: usize, column: usize) -> Value {
    json!({"method":format!("textDocument/{method}"),"id":id,"params":{"textDocument":{"uri":uri},"position":{"line":line,"character":column},"context":{"includeDeclaration":true}}})
}
fn result(responses: &[Value], id: i32) -> &Value {
    let message = responses.iter().find(|r| r["id"] == id).unwrap();
    assert!(message.get("result").is_some(), "{message}");
    &message["result"]
}

fn full_tokens(id: i32, uri: &str) -> Value {
    json!({"id":id,"method":"textDocument/semanticTokens/full","params":{"textDocument":{"uri":uri}}})
}

#[test]
fn initialize_reports_the_compiler_version_and_supported_features() {
    let replies = session(vec![]);
    assert_eq!(replies.len(), 2);
    let init = &replies[0]["result"];
    assert_eq!(init["serverInfo"]["name"], "panda");
    assert_eq!(init["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));

    let capabilities = &init["capabilities"];
    assert_eq!(capabilities["positionEncoding"], "utf-16");
    assert_eq!(
        capabilities["textDocumentSync"],
        json!({"openClose":true,"change":2,"save":true})
    );
    for provider in [
        "hoverProvider",
        "definitionProvider",
        "referencesProvider",
        "documentSymbolProvider",
        "documentFormattingProvider",
    ] {
        assert_eq!(capabilities[provider], true, "{provider}");
    }
    assert_eq!(
        capabilities["completionProvider"]["triggerCharacters"],
        json!(["."])
    );
    assert_eq!(capabilities["semanticTokensProvider"]["full"], true);
    assert_eq!(
        capabilities["experimental"]["pandaStandardCallsProvider"],
        true
    );
}

#[test]
fn save_without_text_republishes_the_current_revision() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("save.panda"));
    let replies = session(vec![
        open(&uri, "fn main()\n  discard unknown\n"),
        json!({"method":"textDocument/didSave","params":{"textDocument":{"uri":uri}}}),
    ]);
    assert_eq!(replies[1]["method"], "textDocument/publishDiagnostics");
    assert_eq!(
        replies[1]["params"]["diagnostics"][0]["data"]["kind"],
        "unknown_name"
    );
    assert_eq!(replies[2], replies[1]);
}

// Decode the wire format as a client would, using the server's legend.
fn tokens(answers: &[Value], id: i32) -> Value {
    let provider = &answers[0]["result"]["capabilities"]["semanticTokensProvider"];
    assert_eq!(provider["full"], true);
    let legend = &provider["legend"];
    assert_eq!(
        legend["tokenModifiers"],
        json!(["declaration", "readonly", "defaultLibrary"])
    );
    let data: Vec<usize> = serde_json::from_value(result(answers, id)["data"].clone()).unwrap();
    let mut decoded = vec![];
    let (mut line, mut column) = (0, 0);
    let (rows, rest) = data.as_chunks::<5>();
    assert!(rest.is_empty());
    for &[lines, offset, width, ty, flags] in rows {
        line += lines;
        column = if lines == 0 { column + offset } else { offset };
        decoded.push(json!([
            line,
            column,
            width,
            legend["tokenTypes"][ty],
            flags
        ]));
    }
    Value::Array(decoded)
}

#[test]
fn semantic_tokens_use_resolved_owners_and_utf16_deltas() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("semantic.panda"));
    let text = r#"use std.text
const limit = 3

type Bag
  n: Int

extend Bag
  fn contains?(_ n: Int) => @n == n

fn 读() -> Int
  limit

fn main()
  discard "🐼".contains?(text.trim("x"))
  discard Bag(n: 3).contains?(读())
"#;
    let answers = session(vec![
        open(&uri, &text.replace('\n', "\r\n")),
        full_tokens(1, &uri),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    assert_eq!(
        tokens(&answers, 1),
        json!([
            [1, 6, 5, "variable", 3],
            [3, 5, 3, "struct", 1],
            [7, 5, 9, "method", 1],
            [9, 3, 1, "function", 1],
            [10, 2, 5, "variable", 2],
            [12, 3, 4, "function", 1],
            [13, 15, 9, "method", 4],
            [13, 30, 4, "function", 4],
            [14, 10, 3, "struct", 0],
            [14, 20, 9, "method", 0],
            [14, 30, 1, "function", 0],
        ])
    );
}

#[test]
fn semantic_tokens_follow_edits_and_exclude_generated_sources() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("sdk.panda"));
    let answers = session(vec![
        open(
            &uri,
            "use std.json\n\nfn main()\n  fails json.DecodeError\n\n  discard try json.decode[Int](\"3\")\n",
        ),
        full_tokens(1, &uri),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main(\n"}]}}),
        full_tokens(2, &uri),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":"fn e\u{301}() -> Int\n  3\n\nfn main()\n  discard é()\n"}]}}),
        full_tokens(3, &uri),
        json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":uri}}}),
        full_tokens(4, &uri),
    ]);
    assert_eq!(
        tokens(&answers, 1),
        json!([
            [2, 3, 4, "function", 1],
            [3, 13, 11, "type", 4],
            [5, 19, 6, "function", 4],
        ])
    );
    assert_eq!(tokens(&answers, 2), json!([]));
    assert_eq!(
        tokens(&answers, 3),
        json!([
            [0, 3, 2, "function", 1],
            [3, 3, 4, "function", 1],
            [4, 10, 1, "function", 0],
        ])
    );
    let closed = answers.iter().find(|r| r["id"] == 4).unwrap();
    assert_eq!(closed["error"]["code"], -32602);
}

#[test]
fn hover_uses_catalog_signatures_for_checked_prelude_calls() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("prompt.panda"));
    let answers = session(vec![
        open(
            &uri,
            "fn main()\n  fails InputError\n  uses Console\n\n  do print(try do read_stdin())\n  do print(\"print\")\n",
        ),
        ask(1, "hover", &uri, 4, 6),
        ask(2, "hover", &uri, 4, 20),
        ask(3, "hover", &uri, 5, 13),
        ask(4, "definition", &uri, 4, 6),
    ]);
    for (id, signature, start, end) in [
        (1, "print[T](_ value: T) -> Unit", 5, 10),
        (2, "read_stdin() -> String", 18, 28),
    ] {
        let reply = result(&answers, id);
        let hover = reply["contents"]["value"].as_str().expect("prelude hover");
        assert!(
            hover.starts_with(signature) && hover.contains("uses Console"),
            "{hover}"
        );
        assert_eq!(
            reply["range"],
            json!({
                "start":{"line":4,"character":start}, "end":{"line":4,"character":end}
            })
        );
    }
    assert!(result(&answers, 3).is_null());
    assert!(result(&answers, 4).is_null());
}

#[test]
fn standard_calls_require_checked_invocations_and_report_catalog_names() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("calls.panda"));
    let text = r#"use std.text.trim
use std.text.repeat

type Bag
  n: Int

extend Bag
  fn get() -> Int => @n

fn main()
  fails InputError
  uses Console

  discard Bag(n: 4).get()
  discard "std.text.repeat"
  discard [1, 2].get(1)
  discard "🐼".contains?(trim("x"))
  do print(try do read_stdin())
"#;
    let request = |id: i32| json!({"id":id,"method":"panda/standardCalls","params":{"textDocument":{"uri":uri}}});
    let answers = session(vec![
        request(1),
        open(&uri, text),
        request(2),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main()\n  discard [1].get(true)\n"}]}}),
        request(3),
        json!({"id":4,"method":"panda/standardCalls","params":{}}),
    ]);
    assert_eq!(
        answers[0]["result"]["capabilities"]["experimental"]["pandaStandardCallsProvider"],
        true
    );
    for id in [1, 4] {
        let error = answers.iter().find(|r| r["id"] == id).unwrap();
        assert_eq!(error["error"]["code"], -32602);
    }
    let call = |name: &str, line: usize, start: usize, end: usize| {
        json!({
            "name":name,"range":{
                "start":{"line":line,"character":start},
                "end":{"line":line,"character":end}
            }
        })
    };
    assert_eq!(
        result(&answers, 2),
        &json!([
            call("Array.get", 15, 17, 20),
            call("String.contains?", 16, 15, 24),
            call("std.text.trim", 16, 25, 29),
            call("print", 17, 5, 10),
            call("read_stdin", 17, 18, 28),
        ])
    );
    assert_eq!(result(&answers, 3), &json!([]));
}

#[test]
fn unsaved_unicode_edits_reject_stale_versions_and_clear_diagnostics() {
    let temp = Temp::new();
    let file = temp.0.join("new file.panda");
    let uri = file_uri(&file);
    let initial = "fn main()\r\n  discard [\"熊🐼\", unknown]\r\n  discard other\r\n";
    let column = "  discard [\"熊🐼\", ".encode_utf16().count();
    let answers = session(vec![
        open(&uri, initial),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[
            {"range":{"start":{"line":1,"character":column},"end":{"line":1,"character":column+7}},"text":"\"ok\""},
            {"range":{"start":{"line":2,"character":10},"end":{"line":2,"character":15}},"text":"42"}
        ]}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":1},"contentChanges":[{"text":"oops"}]}}),
        ask(1, "formatting", &uri, 0, 0),
        json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":uri}}}),
        json!({"id":2,"method":"textDocument/unknown"}),
    ]);
    let diagnostics = &answers[1]["params"]["diagnostics"];
    assert_eq!(diagnostics.as_array().unwrap().len(), 2, "{diagnostics}");
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({"line":1,"character":column})
    );
    assert_eq!(diagnostics[0]["data"]["kind"], "unknown_name");
    assert_eq!(
        answers[2]["params"]["diagnostics"],
        json!([]),
        "{answers:?}"
    );
    assert_eq!(answers[2]["params"]["version"], 2);
    assert_eq!(
        result(&answers, 1)[0]["newText"],
        "fn main()\n  discard [\"熊🐼\", \"ok\"]\n  discard 42\n"
    );
    assert_eq!(answers[4]["params"]["diagnostics"], json!([]));
    assert_eq!(answers[5]["error"]["code"], -32601);
    assert!(!file.exists());
}

#[test]
fn scaffold_tests_navigate_to_their_sibling_implementation() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let source = app.join("src/math/square.panda");
    let tests = app.join("src/math/square_test.panda");
    let (source_uri, test_uri) = (file_uri(&source), file_uri(&tests));
    let answers = session(vec![
        open(&source_uri, &fs::read_to_string(source).unwrap()),
        open(&test_uri, &fs::read_to_string(tests).unwrap()),
        ask(1, "definition", &test_uri, 1, 9),
        ask(2, "references", &source_uri, 0, 8),
    ]);
    assert_eq!(result(&answers, 1)["uri"], source_uri);
    let references = result(&answers, 2).as_array().unwrap();
    assert_eq!(
        references.iter().filter(|r| r["uri"] == test_uri).count(),
        2
    );
}

#[test]
fn unsaved_project_uses_shared_resolution_without_touching_files() {
    let temp = Temp::new();
    let app = temp.package("editor", false);
    let main = app.join("src/main.panda");
    let helper = app.join("src/helper.panda");
    let (entry, callee) = (file_uri(&main), file_uri(&helper));
    let previous = fs::read(&main).unwrap();
    fs::write(&helper, "fn calculate() -> String\n  \"file\"\n").unwrap();
    fs::remove_file(app.join("Panda.lock")).unwrap();
    let answers = session(vec![
        open(
            &entry,
            "fn main()\n  uses Console\n\n  let n: Int = calculate()\n  do print(n)\n",
        ),
        open(&callee, "## Answer for 🐼\nfn calculate() -> Int\n  42\n"),
        ask(1, "definition", &entry, 3, 16),
        ask(2, "references", &callee, 1, 5),
        ask(3, "hover", &entry, 3, 19),
        ask(4, "documentSymbol", &callee, 0, 0),
        ask(5, "completion", &entry, 3, 17),
        full_tokens(6, &entry),
        json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":callee}}}),
    ]);
    assert_eq!(
        answers[1]["params"]["diagnostics"][0]["code"], "E0301",
        "{answers:?}"
    );
    assert_eq!(answers[2]["params"]["diagnostics"], json!([]));
    assert_eq!(answers[3]["params"]["diagnostics"], json!([]));
    assert_eq!(result(&answers, 1)["uri"], callee);
    assert_eq!(result(&answers, 1)["range"]["start"]["line"], 1);
    assert_eq!(result(&answers, 2).as_array().unwrap().len(), 2);
    assert!(
        result(&answers, 3)["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Answer for 🐼")
    );
    assert_eq!(result(&answers, 4)[0]["kind"], 12);
    assert_eq!(result(&answers, 5)[0]["label"], "calculate");
    assert_eq!(
        tokens(&answers, 6),
        json!([
            [0, 3, 4, "function", 1],
            [3, 15, 9, "function", 0],
            [4, 5, 5, "function", 4]
        ])
    );
    let last = &answers[answers.len() - 2]["params"];
    assert_eq!(last["uri"], entry);
    assert_eq!(last["diagnostics"][0]["code"], "E0301");
    assert_eq!(fs::read(&main).unwrap(), previous);
    assert_eq!(
        fs::read_to_string(&helper).unwrap(),
        "fn calculate() -> String\n  \"file\"\n"
    );
    assert!(!app.join("Panda.lock").exists());
}

#[test]
fn standalone_and_standard_names_work_during_edits() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("demo.panda"));
    let answers = session(vec![
        open(
            &uri,
            "use std.text\n\nfn answer() -> String\n  text.trim(\" 🐼 \")\n\nfn main()\n  discard answer()\n",
        ),
        ask(1, "hover", &uri, 3, 8),
        ask(2, "definition", &uri, 6, 12),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"use std.text\n\nfn main()\n  discard text.sp"}]}}),
        ask(3, "completion", &uri, 3, 17),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":"use Array.ge"}]}}),
        ask(4, "completion", &uri, 0, 12),
    ]);
    assert!(
        result(&answers, 1)["contents"]["value"]
            .as_str()
            .unwrap()
            .starts_with("trim("),
        "{answers:?}"
    );
    assert_eq!(result(&answers, 2)["range"]["start"]["line"], 2);
    assert_eq!(result(&answers, 3)[0]["label"], "split");
    assert_eq!(result(&answers, 4), &json!([]));
    assert!(
        result(&answers, 3)[0]["detail"]
            .as_str()
            .unwrap()
            .contains("by: String")
    );
}

#[test]
fn text_removal_hover_and_completion_share_positional_signatures() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("text.panda"));
    let source = r#"use std.text
fn main()
  discard text.remove_prefix("🐼a", "🐼")
  discard text.remove_suffix("a🐼", "🐼")
"#;
    let column = "  discard text.remove_".len();
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 2, column),
        ask(2, "hover", &uri, 3, column),
        ask(3, "completion", &uri, 2, column),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    let offered = result(&answers, 3).as_array().unwrap();
    for (id, name) in [(1, "remove_prefix"), (2, "remove_suffix")] {
        let signature = format!("{name}(_ arg1: String, _ arg2: String) -> String");
        assert_eq!(result(&answers, id)["contents"]["value"], signature);
        let mut matches = offered.iter().filter(|item| item["label"] == name);
        assert_eq!(matches.next().unwrap()["detail"], signature);
        assert!(matches.next().is_none());
    }
}

#[test]
fn refuses_invalid_or_oversized_frames() {
    for input in [
        "Content-Length: 330000000\r\n\r\n",
        "Content-Length: 1\r\nContent-Length: 2\r\n\r\n{}",
        "Invalid\r\n\r\n{}",
        "Content-Length: 8\r\n\r\n{}",
    ] {
        let mut result = vec![];
        assert!(panda_lang::project::language_server(input.as_bytes(), &mut result).is_err());
        assert!(result.is_empty());
    }
}

#[test]
fn file_read_bytes_hover_and_completion_include_the_owned_result_and_permissions() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("files.panda"));
    let source = "use std.fs\nfn main()\n  fails fs.FileError\n  uses FileSystem.Read\n\n  discard try do fs.read_bytes(\"blob\")\n";
    let column = "  discard try do fs.".len();
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 5, column + 2),
        ask(2, "completion", &uri, 5, column),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    let detail =
        "read_bytes(_ path: String) -> Buffer[Byte] fails std.fs.FileError uses FileSystem.Read";
    assert_eq!(result(&answers, 1)["contents"]["value"], detail);
    let item = result(&answers, 2)
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "read_bytes")
        .unwrap();
    assert_eq!(item["detail"], detail);
}

#[test]
fn path_hover_and_completion_expose_positional_parameters_and_failures() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("paths.panda"));
    let source = r#"use std.path
fn main()
  fails path.PathError

  discard path.stem("file")
  discard try path.with_extension("file", "txt")
  discard try path.with_name("file", "data.json")
  discard try path.with_stem("file", "data")
  discard try path.normalize("a/../file")
  discard path.absolute?("file")
"#;
    let column = "  discard path.".len();
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 4, column + 1),
        ask(2, "hover", &uri, 5, column + 5),
        ask(3, "completion", &uri, 4, column),
        ask(4, "hover", &uri, 6, column + 5),
        ask(5, "hover", &uri, 7, column + 5),
        ask(6, "hover", &uri, 8, column + 5),
        ask(7, "hover", &uri, 9, column + 1),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    let completions = result(&answers, 3).as_array().unwrap();
    for (id, name, detail) in [
        (1, "stem", "stem(_ arg1: String) -> String"),
        (
            2,
            "with_extension",
            "with_extension(_ arg1: String, _ arg2: String) -> String fails std.path.PathError",
        ),
        (
            4,
            "with_name",
            "with_name(_ arg1: String, _ arg2: String) -> String fails std.path.PathError",
        ),
        (
            5,
            "with_stem",
            "with_stem(_ arg1: String, _ arg2: String) -> String fails std.path.PathError",
        ),
        (
            6,
            "normalize",
            "normalize(_ arg1: String) -> String fails std.path.PathError",
        ),
        (
            7,
            "absolute?",
            "absolute?(_ arg1: String) -> Bool forbids HeapAlloc",
        ),
    ] {
        assert_eq!(result(&answers, id)["contents"]["value"], detail);
        let item = completions
            .iter()
            .find(|item| item["label"] == name)
            .unwrap();
        assert_eq!(item["detail"], detail);
    }
}

#[test]
fn utc_arithmetic_hover_and_completion_use_the_same_checked_contracts() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("dates.panda"));
    let source = r#"use std.time
fn main()
  fails Bounds, Overflow

  let offset = time.millis_of_day(-1)
  let ms = try time.from_unix_days(0, millis_of_day: offset)
  discard try time.add_days(ms, -1)
  let y = time.year(ms)
  let m = time.month(ms)
  let d = time.day(ms)
  discard time.leap_year?(y)
  discard try time.days_in_month(year: y, month: m)
  discard try time.from_date(year: y, month: m, day: d, millis_of_day: offset)
"#;
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 4, 21),
        ask(2, "hover", &uri, 5, 21),
        ask(3, "hover", &uri, 6, 20),
        ask(4, "completion", &uri, 4, "  let offset = time.".len()),
        ask(5, "hover", &uri, 7, 16),
        ask(6, "hover", &uri, 8, 16),
        ask(7, "hover", &uri, 9, 16),
        ask(8, "hover", &uri, 10, 16),
        ask(9, "hover", &uri, 11, 20),
        ask(10, "hover", &uri, 12, 20),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    let offered = result(&answers, 4).as_array().unwrap();
    for (id, name, detail) in [
        (
            1,
            "millis_of_day",
            "millis_of_day(_ millis: Int) -> Int forbids HeapAlloc",
        ),
        (
            2,
            "from_unix_days",
            "from_unix_days(_ days: Int, millis_of_day: Int) -> Int fails Bounds, Overflow forbids HeapAlloc",
        ),
        (
            3,
            "add_days",
            "add_days(_ millis: Int, _ days: Int) -> Int fails Overflow forbids HeapAlloc",
        ),
        (5, "year", "year(_ millis: Int) -> Int forbids HeapAlloc"),
        (6, "month", "month(_ millis: Int) -> Int forbids HeapAlloc"),
        (7, "day", "day(_ millis: Int) -> Int forbids HeapAlloc"),
        (
            8,
            "leap_year?",
            "leap_year?(_ year: Int) -> Bool forbids HeapAlloc",
        ),
        (
            9,
            "days_in_month",
            "days_in_month(year: Int, month: Int) -> Int fails Bounds forbids HeapAlloc",
        ),
        (
            10,
            "from_date",
            "from_date(year: Int, month: Int, day: Int, millis_of_day: Int) -> Int fails Bounds, Overflow forbids HeapAlloc",
        ),
    ] {
        assert_eq!(result(&answers, id)["contents"]["value"], detail);
        let mut matches = offered.iter().filter(|item| item["label"] == name);
        assert_eq!(matches.next().unwrap()["detail"], detail);
        assert!(matches.next().is_none());
    }
    for helper in [
        "compose_millis",
        "calendar_div",
        "calendar_mod",
        "march_start",
        "calendar_part",
    ] {
        assert!(!offered.iter().any(|item| item["label"] == helper));
    }
}

#[test]
fn math_calls_offer_their_checked_signatures() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("math.panda"));
    let source = r#"use std.math
fn main()
  fails DivisionByZero, InexactDivision, Overflow

  let items = [1, 2]
  discard try math.sum(items)
  discard math.minimum(items)
  discard math.sign(0)
  discard math.even?(2)
  discard math.odd?(-1)
  discard try math.gcd(4, 6)
  discard try math.lcm(4, 6)
  discard try math.pow(-2, 63)
  discard try math.ceil_div(-5, 2)
  discard try math.round_div_even(5, -2)
"#;
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 5, 20),
        ask(2, "hover", &uri, 6, 16),
        ask(3, "completion", &uri, 6, 15),
        ask(4, "hover", &uri, 7, 16),
        ask(5, "hover", &uri, 8, 19),
        ask(6, "hover", &uri, 9, 18),
        ask(7, "hover", &uri, 10, 20),
        ask(8, "hover", &uri, 11, 20),
        ask(9, "hover", &uri, 12, 20),
        ask(10, "hover", &uri, 13, 20),
        ask(11, "hover", &uri, 14, 20),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    assert_eq!(
        result(&answers, 1)["contents"]["value"],
        "sum(_ items: Array[Int]) -> Int fails Overflow forbids HeapAlloc"
    );
    assert_eq!(
        result(&answers, 2)["contents"]["value"],
        "minimum(_ items: Array[Int]) -> Option[Int] forbids HeapAlloc"
    );
    let offered = result(&answers, 3).as_array().unwrap();
    for name in ["sum", "product", "minimum", "maximum", "min", "max"] {
        assert_eq!(offered.iter().filter(|v| v["label"] == name).count(), 1);
    }
    for (id, name, detail) in [
        (4, "sign", "sign(_ value: Int) -> Int forbids HeapAlloc"),
        (5, "even?", "even?(_ value: Int) -> Bool forbids HeapAlloc"),
        (6, "odd?", "odd?(_ value: Int) -> Bool forbids HeapAlloc"),
        (
            7,
            "gcd",
            "gcd(_ left: Int, _ right: Int) -> Int fails Overflow forbids HeapAlloc",
        ),
        (
            8,
            "lcm",
            "lcm(_ left: Int, _ right: Int) -> Int fails Overflow forbids HeapAlloc",
        ),
        (
            9,
            "pow",
            "pow(_ base: Int, _ exponent: Int) -> Int fails DivisionByZero, InexactDivision, Overflow forbids HeapAlloc",
        ),
        (
            10,
            "ceil_div",
            "ceil_div(_ dividend: Int, _ divisor: Int) -> Int fails DivisionByZero, Overflow forbids HeapAlloc",
        ),
        (
            11,
            "round_div_even",
            "round_div_even(_ dividend: Int, _ divisor: Int) -> Int fails DivisionByZero, Overflow forbids HeapAlloc",
        ),
    ] {
        assert_eq!(result(&answers, id)["contents"]["value"], detail);
        let mut matches = offered.iter().filter(|item| item["label"] == name);
        assert_eq!(matches.next().unwrap()["detail"], detail);
        assert!(matches.next().is_none());
    }
}

#[test]
fn collections_hover_and_completion_share_the_standard_contracts() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("collections.panda"));
    let source = r#"use std.collections
fn main()
  discard collections.sorted?([1])
  discard collections.frequencies([2])
  discard collections.union([1], [2])
  discard collections.intersection([1], [2])
  discard collections.difference([1], [2])
  discard collections.subset?([1], [2])
  discard collections.disjoint?([1], [2])
  discard collections.symmetric_difference([1], [2])
  discard collections.lower_bound([1], 2)
  discard collections.upper_bound([1], 2)
  discard collections.unique?([1])
  discard collections.duplicates([1])
  discard collections.min_index([1])
  discard collections.max_index([1])
  discard collections.merge_sorted([1], [2])
"#;
    let column = "  discard collections.".len();
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 2, column + 2),
        ask(2, "hover", &uri, 3, column + 2),
        ask(3, "completion", &uri, 3, column),
        ask(4, "hover", &uri, 4, column + 2),
        ask(5, "hover", &uri, 5, column + 2),
        ask(6, "hover", &uri, 6, column + 2),
        ask(7, "hover", &uri, 7, column + 2),
        ask(8, "hover", &uri, 8, column + 2),
        ask(9, "hover", &uri, 9, column + 2),
        ask(10, "hover", &uri, 10, column + 2),
        ask(11, "hover", &uri, 11, column + 2),
        ask(12, "hover", &uri, 12, column + 2),
        ask(13, "hover", &uri, 13, column + 2),
        ask(14, "hover", &uri, 14, column + 2),
        ask(15, "hover", &uri, 15, column + 2),
        ask(16, "hover", &uri, 16, column + 2),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    let completions = result(&answers, 3).as_array().unwrap();
    for (id, name, detail) in [
        (
            1,
            "sorted?",
            "sorted?[T: Ordered](_ items: Array[T]) -> Bool",
        ),
        (
            2,
            "frequencies",
            "frequencies[T](_ items: Array[T]) -> Map[T, Int]  [T is a Map key]",
        ),
        (
            4,
            "union",
            "union[T](_ left: Array[T], _ right: Array[T]) -> Array[T]  [T is a Map key]",
        ),
        (
            5,
            "intersection",
            "intersection[T](_ left: Array[T], _ right: Array[T]) -> Array[T]  [T is a Map key]",
        ),
        (
            6,
            "difference",
            "difference[T](_ left: Array[T], _ right: Array[T]) -> Array[T]  [T is a Map key]",
        ),
        (
            7,
            "subset?",
            "subset?[T](_ left: Array[T], _ right: Array[T]) -> Bool  [T is a Map key]",
        ),
        (
            8,
            "disjoint?",
            "disjoint?[T](_ left: Array[T], _ right: Array[T]) -> Bool  [T is a Map key]",
        ),
        (
            9,
            "symmetric_difference",
            "symmetric_difference[T](_ left: Array[T], _ right: Array[T]) -> Array[T]  [T is a Map key]",
        ),
        (
            10,
            "lower_bound",
            "lower_bound[T: Ordered](_ items: Array[T], _ value: T) -> Int  [items sorted by T.before?]",
        ),
        (
            11,
            "upper_bound",
            "upper_bound[T: Ordered](_ items: Array[T], _ value: T) -> Int  [items sorted by T.before?]",
        ),
        (
            12,
            "unique?",
            "unique?[T](_ items: Array[T]) -> Bool  [T is a Map key]",
        ),
        (
            13,
            "duplicates",
            "duplicates[T](_ items: Array[T]) -> Array[T]  [T is a Map key]",
        ),
        (
            14,
            "min_index",
            "min_index[T: Ordered](_ items: Array[T]) -> Option[Int]",
        ),
        (
            15,
            "max_index",
            "max_index[T: Ordered](_ items: Array[T]) -> Option[Int]",
        ),
        (
            16,
            "merge_sorted",
            "merge_sorted[T: Ordered](_ left: Array[T], _ right: Array[T]) -> Array[T]  [both inputs sorted by T.before?]",
        ),
    ] {
        let hover = &result(&answers, id)["contents"]["value"];
        assert_eq!(hover, detail);
        let mut matches = completions.iter().filter(|item| item["label"] == name);
        assert_eq!(matches.next().unwrap()["detail"], detail);
        assert!(matches.next().is_none());
    }
    for private in [
        "ordered?",
        "extreme_index",
        "insertion_index",
        "key_set",
        "selected_keys",
        "disjoint_keys?",
    ] {
        assert!(!completions.iter().any(|c| c["label"] == private));
    }
}

#[test]
fn method_locations_and_contracts_follow_the_resolved_receiver() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("queries.panda"));
    let text = r#"type Bag
  n: Int

extend Bag
  fn contains?(_ n: Int) => @n == n

fn main()
  fails Bounds

  let names = ["a", "b"]
  let counts = Map[String, Int]()
  discard "🐼".contains?("a")
  discard names.contains?("a")
  discard counts.contains?("a")
  discard counts.values().contains?(1)
  discard Bag(n: 3).contains?(3)
  discard try names.get(0).require(Bounds)
  discard "a".graphemes().count()
  discard names.count("a")
  discard names.last_index_of("b")
  discard names.starts_with?(["a"])
  discard names.ends_with?([])
  mut rows = names
  try rows.truncate!(1)
  rows.clear!()
  try rows.truncate!(0)
  discard names.first().value_or("")
  discard names.first().some?()
  discard names.first().none?()
"#;
    let pos = |id, method, line: usize, token: &str| {
        let row = text.lines().nth(line).unwrap();
        let column = row[..row.find(token).unwrap()].encode_utf16().count();
        ask(id, method, &uri, line, column + 1)
    };
    let answers = session(vec![
        open(&uri, text),
        pos(1, "hover", 11, "contains?"),
        pos(2, "hover", 12, "contains?"),
        pos(3, "hover", 13, "contains?"),
        pos(4, "hover", 14, "values"),
        pos(5, "hover", 14, "contains?"),
        pos(6, "hover", 15, "contains?"),
        pos(7, "hover", 16, "require"),
        pos(8, "hover", 17, "count"),
        pos(9, "hover", 18, "count"),
        pos(10, "references", 12, "contains?"),
        pos(11, "references", 13, "contains?"),
        pos(12, "definition", 12, "contains?"),
        pos(13, "definition", 15, "contains?"),
        pos(14, "hover", 19, "last_index_of"),
        pos(15, "hover", 20, "starts_with?"),
        pos(16, "hover", 21, "ends_with?"),
        pos(17, "hover", 23, "truncate!"),
        pos(18, "hover", 24, "clear!"),
        pos(19, "references", 23, "truncate!"),
        pos(20, "references", 24, "clear!"),
        pos(21, "hover", 26, "value_or"),
        pos(22, "hover", 27, "some?"),
        pos(23, "hover", 28, "none?"),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    for (id, prefix) in [
        (1, "String.contains?(_ pattern: String)"),
        (
            2,
            "Array[T].contains?(_ value: T) -> Bool forbids HeapAlloc",
        ),
        (3, "Map[K, V].contains?(_ key: K) -> Bool forbids HeapAlloc"),
        (4, "Map[K, V].values() -> Array[V]"),
        (5, "Array[T].contains?"),
        (7, "Option[T].require(_ error: E) -> T fails E"),
        (8, "String.Graphemes.count() -> Int"),
        (9, "Array[T].count(_ value: T) -> Int"),
        (14, "Array[T].last_index_of(_ value: T) -> Option[Int]"),
        (15, "Array[T].starts_with?(_ prefix: Array[T]) -> Bool"),
        (16, "Array[T].ends_with?(_ suffix: Array[T]) -> Bool"),
        (17, "Array[T].truncate!(_ length: Int) -> Unit fails Bounds"),
        (18, "Array[T].clear!() -> Unit"),
        (
            21,
            "Option[T].value_or(_ fallback: T) -> T forbids HeapAlloc",
        ),
        (22, "Option[T].some?() -> Bool forbids HeapAlloc"),
        (23, "Option[T].none?() -> Bool forbids HeapAlloc"),
    ] {
        let hover = result(&answers, id);
        assert!(
            hover["contents"]["value"]
                .as_str()
                .is_some_and(|s| s.starts_with(prefix)),
            "{id}: {hover}"
        );
    }
    let unicode_column = "  discard \"🐼\".".encode_utf16().count();
    let range = &result(&answers, 1)["range"];
    assert_eq!(range["start"]["character"], unicode_column);
    assert_eq!(
        range["end"]["character"],
        unicode_column + "contains?".len()
    );
    let lines = |id| {
        result(&answers, id)
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["range"]["start"]["line"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(lines(10), [12, 14]);
    assert_eq!(lines(11), [13]);
    assert_eq!(lines(19), [23, 25]);
    assert_eq!(lines(20), [24]);
    assert!(result(&answers, 12).is_null());
    assert_eq!(result(&answers, 13)["range"]["start"]["line"], 4);
    assert!(
        result(&answers, 6)["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Bag.contains?")
    );
}

#[test]
fn map_removal_and_clear_have_their_own_contracts_and_references() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("remove.panda"));
    let source = r#"fn main()
  fails Bounds

  mut items = [0]
  mut table = Map[String, Int]()
  discard try items.remove!(0)
  discard table.remove!("a")
  discard table.remove!("b")
  discard table.get_or_insert!("a", 1)
  table.merge!(table)
  items.clear!()
  table.clear!()
"#;
    let column = "  discard table.rem".len();
    let read_only = file_uri(&temp.0.join("immutable.panda"));
    let partial = "fn main()\n  let table = Map[String, Int]()\n  discard table.";
    let messages = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 6, column),
        ask(2, "references", &uri, 6, column),
        ask(3, "completion", &uri, 6, column),
        ask(5, "hover", &uri, 8, column),
        ask(6, "hover", &uri, 9, "  table.mer".len()),
        ask(7, "completion", &uri, 9, "  table.".len()),
        ask(8, "hover", &uri, 11, "  table.cl".len()),
        ask(9, "references", &uri, 11, "  table.cl".len()),
        open(&read_only, partial),
        ask(4, "completion", &read_only, 2, "  discard table.".len()),
    ]);
    assert_eq!(messages[1]["params"]["diagnostics"], json!([]));
    let signature = "Map[K, V].remove!(_ key: K) -> Option[V]";
    assert_eq!(result(&messages, 1)["contents"]["value"], signature);
    for (id, label, contract) in [
        (
            5,
            "get_or_insert!",
            "Map[K, V].get_or_insert!(_ key: K, _ value: V) -> V",
        ),
        (6, "merge!", "Map[K, V].merge!(_ other: Map[K, V]) -> Unit"),
        (8, "clear!", "Map[K, V].clear!() -> Unit"),
    ] {
        assert_eq!(result(&messages, id)["contents"]["value"], contract);
        assert!(
            result(&messages, 7)
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["label"] == label && item["detail"] == contract)
        );
    }
    let lines = |id| {
        result(&messages, id)
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["range"]["start"]["line"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(lines(2), [6, 7]);
    assert_eq!(lines(9), [11]);
    let completions = result(&messages, 3).as_array().unwrap();
    assert_eq!(completions.len(), 1);
    assert_eq!(completions[0]["label"], "remove!");
    assert_eq!(completions[0]["detail"], signature);
    let read_only = result(&messages, 4).as_array().unwrap();
    assert!(read_only.iter().any(|item| item["label"] == "get"));
    for (method, payload) in [("key_at", "K"), ("value_at", "V")] {
        let signature =
            format!("Map[K, V].{method}(_ index: Int) -> Option[{payload}] forbids HeapAlloc");
        let item = read_only
            .iter()
            .find(|item| item["label"] == method)
            .unwrap();
        assert!(
            item["detail"].as_str().unwrap().starts_with(&signature),
            "{item}"
        );
    }
    assert!(
        read_only
            .iter()
            .all(|item| !item["label"].as_str().unwrap().ends_with('!'))
    );
}

#[test]
fn json_error_paths_use_their_own_catalog_identity_in_editor_and_inspect() {
    let temp = Temp::new();
    let app = temp.package("paths", false);
    let file = app.join("src/main.panda");
    let uri = file_uri(&file);
    let source = r#"use std.json

fn main()
  match json.validate("[")
    Ok(_) -> ()
    Err(problem) -> discard problem.path()
  match json.encode(1)
    Ok(_) -> ()
    Err(problem) -> discard problem.path()
"#;
    fs::write(&file, source).unwrap();
    let column = "    Err(problem) -> discard problem.".len();
    let answers = session(vec![
        open(&uri, source),
        ask(1, "completion", &uri, 5, column),
        ask(2, "hover", &uri, 5, column + 1),
        ask(3, "completion", &uri, 8, column),
        ask(4, "hover", &uri, 8, column + 1),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    let report = json_output(&app, &["inspect", "main", "--json"], 0);
    for (i, owner) in ["std.json.DecodeError", "std.json.EncodeError"]
        .iter()
        .enumerate()
    {
        let id = i as i32 * 2 + 1;
        let method = format!("{owner}.path");
        let expected = format!("{method}() -> String");
        let items = result(&answers, id).as_array().unwrap();
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0]["label"], "path");
        assert_eq!(items[0]["detail"], expected);
        assert_eq!(result(&answers, id + 1)["contents"]["value"], expected);
        let site = &report["builtinCalls"][i];
        assert_eq!(site["receiver"], *owner);
        assert_eq!(site["name"], method);
    }
}

#[test]
fn result_predicates_have_distinct_contracts_and_receiver_completions() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("result.panda"));
    let text = r#"fn main()
  let item = 1 + 2
  discard item.ok?()
  discard item.err?()
  discard (Int.max + 1).ok?()
"#;
    let column = "  discard item.".len();
    let partial = "fn main()\n  let item = 1 + 2\n  discard item.\n";
    let answers = session(vec![
        open(&uri, text),
        ask(1, "hover", &uri, 2, column + 1),
        ask(2, "hover", &uri, 3, column + 1),
        ask(3, "references", &uri, 2, column + 1),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":partial}]}}),
        ask(4, "completion", &uri, 2, column),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    let items = result(&answers, 4).as_array().unwrap();
    assert_eq!(items.len(), 2);
    for (id, name) in [(1, "ok?"), (2, "err?")] {
        let hover = &result(&answers, id)["contents"]["value"];
        let prefix = format!("Result[T, E].{name}() -> Bool forbids HeapAlloc");
        assert!(hover.as_str().unwrap().starts_with(&prefix), "{hover}");
        assert!(
            items
                .iter()
                .any(|i| i["label"] == name && i["detail"] == *hover)
        );
    }
    let refs = result(&answers, 3).as_array().unwrap();
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0]["range"]["start"]["line"], 2);
    assert_eq!(refs[1]["range"]["start"]["line"], 4);
}

#[test]
fn result_completion_requires_a_handled_payload_and_a_readable_receiver() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("outcome.panda"));
    for (init, receiver, available) in [
        ("let x = nested()", "x", false),
        ("let x = nested()", "(try x)", true),
        ("let x = Buffer([1].length(), 0)", "x", false),
        ("let x = Buffer([1].length(), 0)", "(take x)", true),
        ("let n = [1].length()", "Buffer(n, 0)", true),
    ] {
        let text = format!(
            "fn nested() -> Result[Int, Overflow]\n  fails Bounds\n\n  1 + 2\n\nfn main()\n  fails Bounds\n\n  {init}\n  discard {receiver}."
        );
        let (line, last) = text.lines().enumerate().last().unwrap();
        let answers = session(vec![
            open(&uri, &text),
            ask(1, "completion", &uri, line, last.len()),
        ]);
        let labels: Vec<_> = result(&answers, 1)
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["label"].as_str().unwrap())
            .collect();
        let expected: &[&str] = if available { &["err?", "ok?"] } else { &[] };
        assert_eq!(labels, expected, "{text}");
        for name in labels {
            panda_lang::check(&format!("{text}{name}()\n")).unwrap();
        }
    }
}

#[test]
fn incomplete_members_offer_only_applicable_methods_without_editing_the_buffer() {
    let temp = Temp::new();
    let path = temp.0.join("scratch.panda");
    let uri = file_uri(&path);
    let mut messages = vec![];
    for (id, binding, expr) in [
        (1, "let data = [1]", "data."),
        (2, "mut data = [1]", "data."),
        (3, "let data = Map[String, Int]()", "data.val"),
        (4, "let data = Map[String, Int]()", "data.keys().ind"),
        (5, "let data = [1]", "data.get(0).re"),
        (6, "mut data = Buffer[Byte](2, 0)", "data."),
        (7, "let data = [Row(n: 7)]", "data."),
        (8, "let data = [1]", "data.reversed()."),
        (9, "let data = \"🐼\"", "data.bytes()."),
        (10, "let data = [1]", "data.con"),
        (12, "let data = [1]", "data.get(0)."),
        (13, "mut data: Array[Buffer[Int]] = []", "data."),
        (14, "let data: Array[Buffer[Int]] = []", "data."),
        (15, "mut data: Array[Buffer[Int]] = []", "data.pop!()."),
        (16, "let data: Option[Buffer[Int]] = None", "data."),
    ] {
        let line = format!("  discard {expr}");
        let source = format!("type Row\n  n: Int\n\nfn main()\n  {binding}\n{line}\n");
        if id == 1 {
            messages.push(open(&uri, &source));
        } else {
            messages.push(json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":id},"contentChanges":[{"text":source}]}}));
        }
        messages.push(ask(id, "completion", &uri, 5, line.encode_utf16().count()));
    }
    messages.push(ask(11, "hover", &uri, 5, 16));
    let answers = session(messages);
    let labels = |id| {
        result(&answers, id)
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                assert_eq!(v["kind"], 2);
                assert!(v.get("insertText").is_none() && v.get("textEdit").is_none());
                v["label"].as_str().unwrap()
            })
            .collect::<Vec<_>>()
    };
    assert!(labels(1).contains(&"view"));
    assert!(labels(1).iter().all(|name| !name.ends_with('!')));
    for name in [
        "append!",
        "push!",
        "insert!",
        "pop!",
        "truncate!",
        "clear!",
        "remove!",
        "swap!",
        "reverse!",
        "rotate!",
    ] {
        assert!(labels(2).contains(&name));
    }
    assert!(!labels(2).contains(&"trim_last!"));
    assert_eq!(labels(3), ["value_at", "values"]);
    assert_eq!(labels(4), ["index_of"]);
    assert_eq!(labels(5), ["require"]);
    assert!(labels(6).contains(&"set!") && !labels(6).contains(&"fill!"));
    assert!(labels(7).contains(&"get"));
    for name in ["contains?", "last_index_of", "starts_with?", "ends_with?"] {
        assert!(labels(1).contains(&name));
        assert!(!labels(7).contains(&name));
    }
    assert!(labels(8).contains(&"count") && !labels(8).contains(&"view"));
    assert_eq!(labels(9), ["get", "length", "view"]);
    assert_eq!(labels(10), ["contains?"]);
    assert_eq!(labels(12), ["none?", "require", "some?", "value_or"]);
    assert_eq!(
        labels(13),
        ["clear!", "length", "pop!", "push!", "truncate!"]
    );
    assert_eq!(labels(14), ["length"]);
    assert_eq!(labels(15), ["none?", "require", "some?"]);
    assert!(labels(16).is_empty());
    for (id, member, signature) in [
        (
            6,
            "set!",
            "Buffer[Byte].set!(_ index: Int, _ value: Int) -> Unit fails Bounds",
        ),
        (
            2,
            "swap!",
            "Array[T].swap!(_ first: Int, _ second: Int) -> Unit fails Bounds",
        ),
        (2, "reverse!", "Array[T].reverse!() -> Unit"),
        (13, "push!", "Array[T].push!(take _ value: T) -> Unit"),
        (2, "rotate!", "Array[T].rotate!(_ distance: Int) -> Unit"),
        (
            2,
            "truncate!",
            "Array[T].truncate!(_ length: Int) -> Unit fails Bounds",
        ),
        (2, "clear!", "Array[T].clear!() -> Unit"),
        (9, "get", "View[Byte].get(_ index: Int) -> Option[Int]"),
        (9, "view", "View[Byte].view() -> View[Byte]"),
    ] {
        let item = result(&answers, id)
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["label"] == member)
            .unwrap();
        assert!(
            item["detail"].as_str().unwrap().starts_with(signature),
            "{item}"
        );
    }
    assert!(result(&answers, 11).is_null());
    assert!(!path.exists());
}

#[test]
fn open_dependency_overlays_disambiguate_equal_filenames_and_revert_on_close() {
    let temp = Temp::new();
    let app = temp.package("tracker", false);
    let dep = temp.package("pricing", true);
    let main = app.join("src/main.panda");
    let local = app.join("src/rates.panda");
    let foreign = dep.join("src/rates.panda");
    let disk = "pub fn rate() -> String => \"saved\"\n";
    fs::write(&local, "fn local() -> String => \"disk\"\n").unwrap();
    fs::write(&foreign, disk).unwrap();
    edit_dependency(&app, "pricing", Some(("../pricing", "^0.1"))).unwrap();
    let entry = file_uri(&main);
    let other = file_uri(&foreign);
    let helper = file_uri(&local);
    let answers = session(vec![
        open(&other, "pub fn rate() -> Int => 9\n"),
        open(&helper, "fn local() -> Int => 2\n"),
        open(
            &entry,
            "use pricing.rate\n\nfn main()\n  let a: Int = rate()\n  let b: Int = local()\n  discard a\n  discard b\n",
        ),
        ask(1, "definition", &entry, 3, 16),
        ask(2, "definition", &entry, 4, 16),
        ask(3, "hover", &entry, 3, 16),
        json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":other}}}),
        ask(4, "hover", &entry, 3, 16),
    ]);
    assert_eq!(result(&answers, 1)["uri"], other, "{answers:?}");
    assert_eq!(result(&answers, 2)["uri"], helper);
    assert!(result(&answers, 3).to_string().contains("Int"));
    assert!(
        result(&answers, 4).to_string().contains("String"),
        "{answers:?}"
    );
    assert_eq!(fs::read_to_string(foreign).unwrap(), disk);
}

#[test]
fn text_numeric_parsers_offer_the_checked_token_signatures() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("numeric.panda"));
    let source = r#"use std.text
fn main()
  fails text.TextError

  discard try text.parse_decimal("-0.75")
  discard try text.parse_float("1e-6")
"#;
    let column = "  discard try text.parse_".len();
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 4, column),
        ask(2, "hover", &uri, 5, column),
        ask(3, "completion", &uri, 4, column),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    let offered = result(&answers, 3).as_array().unwrap();
    for (id, name, ty) in [(1, "parse_decimal", "Decimal"), (2, "parse_float", "Float")] {
        let signature =
            format!("{name}(_ arg1: String) -> {ty} fails std.text.TextError forbids HeapAlloc");
        assert_eq!(result(&answers, id)["contents"]["value"], signature);
        let mut matches = offered.iter().filter(|item| item["label"] == name);
        assert_eq!(matches.next().unwrap()["detail"], signature);
        assert!(matches.next().is_none());
    }
}

#[test]
fn module_qualified_variants_navigate_to_their_visible_owner() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let uri = file_uri(&app.join("src/main.panda"));
    let data = module_path(&app, "data");
    fs::write(&data, "pkg type State\n  Ready\n  Waiting\n").unwrap();
    let source =
        "use data\n\nfn main()\n  match data.Ready\n    data.Ready -> ()\n    data.Waiting -> ()\n";
    let answers = session(vec![
        open(&uri, source),
        ask(1, "definition", &uri, 3, 15),
        ask(2, "hover", &uri, 4, 11),
        full_tokens(3, &uri),
    ]);
    assert_eq!(answers[1]["params"]["diagnostics"], json!([]));
    assert_eq!(
        result(&answers, 1)["uri"],
        file_uri(&data.canonicalize().unwrap())
    );
    assert!(
        result(&answers, 2)["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("State")
    );
    assert_eq!(
        tokens(&answers, 3),
        json!([
            [2, 3, 4, "function", 1],
            [3, 13, 5, "enumMember", 0],
            [4, 9, 5, "enumMember", 0],
            [5, 9, 7, "enumMember", 0],
        ])
    );
}

#[test]
fn incomplete_namespace_completion_exposes_only_visible_members_and_variants() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("hex", true);
    let library = r#"pub type Error
  InvalidDigit
  TooLarge

pub type Entry[T]
  Found(_ value: T)
  Empty

pkg type Internal
  Secret

type Hidden
  PrivateCase

## Encode a byte sequence.
pub fn encode() -> Int => 42
pkg fn local() => ()
fn private() => ()
"#;
    fs::write(lib.join("src/codec.panda"), library).unwrap();
    edit_dependency(&app, "hex", Some(("../hex", "*"))).unwrap();
    let main = app.join("src/main.panda");
    let previous = fs::read(&main).unwrap();
    let uri = file_uri(&main);
    let replies = session(vec![
        open(&uri, "use hex\n\nfn main()\n  discard hex.\n"),
        ask(1, "completion", &uri, 3, "  discard hex.".len()),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"use hex\n\nfn main()\n  match hex.TooLarge\n    hex.In -> ()\n"}]}}),
        ask(2, "completion", &uri, 4, "    hex.In".len()),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":"use hex\n\nfn main()\n  discard hex.en"}]}}),
        ask(3, "completion", &uri, 3, "  discard hex.en".len()),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":4},"contentChanges":[{"text":"fn main()\n  discard hex."}]}}),
        ask(4, "completion", &uri, 1, "  discard hex.".len()),
    ]);
    let items = result(&replies, 1).as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|i| i["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "Empty",
            "Entry",
            "Error",
            "Found",
            "InvalidDigit",
            "TooLarge",
            "encode"
        ]
    );
    assert_eq!(items[2]["kind"], 13);
    assert!(
        items[6]["detail"]
            .as_str()
            .unwrap()
            .contains("Encode a byte sequence.")
    );
    let found = &items[3];
    assert_eq!(found["kind"], 20);
    assert!(found["detail"].as_str().unwrap().contains("Found(_: T)"));
    assert!(found.get("insertText").is_none());
    assert_eq!(result(&replies, 2), &json!([items[4]]));
    assert_eq!(result(&replies, 3), &json!([items[6]]));
    assert_eq!(result(&replies, 4), &json!([]));
    assert_eq!(fs::read(&main).unwrap(), previous);
}

#[test]
fn local_module_completion_shows_package_variants_without_private_cases() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "data"),
        "pkg type State\n  Ready\n  Waiting\n\ntype Hidden\n  Secret\n",
    )
    .unwrap();
    let uri = file_uri(&app.join("src/main.panda"));
    let replies = session(vec![
        open(&uri, "use data\n\nfn main()\n  discard data.\n"),
        ask(1, "completion", &uri, 3, "  discard data.".len()),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main()\n  let data = [1]\n  discard data.vi"}]}}),
        ask(2, "completion", &uri, 2, "  discard data.vi".len()),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":"use data.State\n\nfn main()\n  discard data."}]}}),
        ask(3, "completion", &uri, 3, "  discard data.".len()),
    ]);
    let items = result(&replies, 1).as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|i| i["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Ready", "State", "Waiting"]
    );
    assert_eq!(result(&replies, 2)[0]["label"], "view");
    assert_eq!(result(&replies, 2)[0]["kind"], 2);
    assert_eq!(result(&replies, 3), &json!([]));
}
