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
            json!({"id":"init","method":"initialize","params":{}}),
            json!({"method":"initialized"}),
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
    assert_eq!(
        replies[0]["result"]["capabilities"]["positionEncoding"],
        "utf-16"
    );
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

#[test]
fn unsaved_unicode_edits_reject_stale_versions_and_clear_diagnostics() {
    let temp = Temp::new();
    let file = temp.0.join("new file.pnd");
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
fn unsaved_project_uses_shared_resolution_without_touching_files() {
    let temp = Temp::new();
    let app = temp.package("editor", false);
    let main = app.join("src/main.pnd");
    let helper = app.join("src/helper.pnd");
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
    let uri = file_uri(&temp.0.join("demo.pnd"));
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
fn math_reductions_offer_their_checked_signatures() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("math.pnd"));
    let source = "use std.math\nfn main()\n  fails Overflow\n\n  let items = [1, 2]\n  discard try math.sum(items)\n  discard math.minimum(items)\n";
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 5, 20),
        ask(2, "hover", &uri, 6, 16),
        ask(3, "completion", &uri, 6, 15),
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
}

#[test]
fn collections_hover_and_completion_share_the_standard_contracts() {
    let temp = Temp::new();
    let uri = file_uri(&temp.0.join("collections.pnd"));
    let source = "use std.collections\nfn main()\n  discard collections.sorted?([1])\n  discard collections.frequencies([2])\n";
    let column = "  discard collections.".len();
    let answers = session(vec![
        open(&uri, source),
        ask(1, "hover", &uri, 2, column + 2),
        ask(2, "hover", &uri, 3, column + 2),
        ask(3, "completion", &uri, 3, column),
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
    ] {
        let hover = &result(&answers, id)["contents"]["value"];
        assert_eq!(hover, detail);
        let item = completions.iter().find(|c| c["label"] == name).unwrap();
        assert_eq!(item["detail"], detail);
    }
    assert!(!completions.iter().any(|c| c["label"] == "ordered?"));
}
