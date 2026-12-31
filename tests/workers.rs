//! A compiled module is shared across workers. Execution state never is.
use panda_lang::{Batch, check};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn batch(source: &str) -> Batch {
    Batch::new(&check(source).unwrap()).unwrap()
}

const LINE: &str = r#"use std.text

fn main()
  fails InputError, text.TextError
  uses Console

  let name = try do read_stdin()
  mut items = [name]
  items.append!(text.upper_ascii(name))
  do print(try text.join(items, with: ":"))
"#;

#[test]
fn concurrent_results_and_storage_are_independent_and_ordered() {
    let jobs = batch(LINE);
    let mut input = String::new();
    let mut expected = String::new();
    for i in 0..120 {
        let line = if i % 3 == 1 {
            String::new()
        } else {
            format!("row{i}🐼{}", "q".repeat((i * 87) % 257))
        };
        input += &format!("{line}\r\n");
        expected += &format!("{line}:{}\n", line.to_ascii_uppercase());
    }
    for workers in [1, 4, 8] {
        assert_eq!(
            jobs.execute(input.as_bytes(), workers).unwrap(),
            expected.as_bytes()
        );
    }
    assert!(jobs.execute(&b""[..], 3).unwrap().is_empty());
    assert_eq!(jobs.execute(&b"x\ny"[..], 8).unwrap(), b"x:X\ny:Y\n");
}

#[test]
fn a_failed_batch_reports_the_first_input_in_order_and_publishes_nothing() {
    let scratch = tempfile::tempdir().unwrap();
    let script = scratch.path().join("rows.panda");
    std::fs::write(
        &script,
        r#"use std.text

fn main()
  fails InputError, text.TextError
  uses Console

  let value = try do read_stdin()
  do print(value)
  do print(try text.parse_int(value))
"#,
    )
    .unwrap();
    for workers in ["1", "2", "8"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_panda"))
            .arg("batch")
            .arg(&script)
            .args(["--workers", workers])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"1\n2\nbad\n3\nbad\n")
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert!(
            stderr.contains("line 3: main failed: std.text.TextError"),
            "{stderr}"
        );
    }
}

#[test]
fn aligned_integer_keys_stay_within_a_worker_budget() {
    let jobs = batch(include_str!("fixtures/key_spacing.panda"));
    let mut input = String::new();
    // File offsets, time intervals, negative keys and IDs varying in both
    // halves of the integer should all have comparable probe costs.
    for step in [
        1i64,
        256,
        4096,
        1_000_000,
        1 << 32,
        (1 << 32) + 1,
        1 << 45,
        -(1 << 51),
    ] {
        input.push_str(&format!("{step}\n"));
    }
    let expected: i64 = (0..4096).map(|i| i * (4096 - i)).sum();
    assert_eq!(
        jobs.execute(input.as_bytes(), 4).unwrap(),
        format!("{expected}\n")
            .repeat(input.lines().count())
            .as_bytes()
    );
}

#[test]
fn nested_json_round_trips_within_one_worker_budget() {
    let jobs = batch(include_str!("fixtures/orders_json.panda"));
    let lines = [r#"{"sku":"P-🐼","quantity":2,"cents":350}"#; 3].join(",");
    let input =
        format!(r#"{{"paid":true,"lines":[{lines}],"city":"東京","order_id":9007199254740993}}"#);
    let output = format!(
        r#"{{"order_id":9007199254740993,"city":"東京","note":null,"paid":true,"lines":[{lines}]}}"#
    );
    let document = |row: &str| format!("[{}]\n", vec![row; 3072].join(","));
    assert_eq!(
        jobs.execute(document(&input).as_bytes(), 1).unwrap(),
        document(&output).as_bytes()
    );
}

#[test]
fn changing_temporary_sizes_reuse_storage_within_one_worker_budget() {
    let jobs = batch(include_str!("fixtures/variable_capacity.panda"));
    assert_eq!(
        jobs.execute(&b"a\nb\n"[..], 2).unwrap(),
        b"8390656\n8390656\n"
    );
}

#[test]
fn worker_contract_and_resource_limits_fail_closed() {
    let network = check("fn main()\n  uses Console, Network\n\n  do print(42)\n").unwrap();
    assert!(Batch::new(&network).is_err());
    let jobs = batch(LINE);
    for workers in [0, 33] {
        assert!(jobs.execute(&b"x"[..], workers).is_err());
    }
    assert!(jobs.execute(&b"\xff"[..], 1).is_err());
    assert!(jobs.execute(&b"\n".repeat(65536)[..], 2).is_err());
    assert!(jobs.execute(&b"a".repeat(1024 * 1024 + 1)[..], 1).is_err());
    let infinite = batch("fn main()\n  uses Console\n\n  while true\n    discard 1\n");
    let issue = infinite.execute(&b"x"[..], 1).unwrap_err();
    assert!(issue.to_string().to_lowercase().contains("fuel"), "{issue}");
    let output =
        batch("fn main()\n  fails InputError\n  uses Console\n\n  do print(try do read_stdin())\n");
    let error = output
        .execute(&b"x".repeat(1024 * 1024)[..], 1)
        .unwrap_err();
    assert!(error.to_string().contains("output exceeds"), "{error}");
    assert_eq!(output.execute(&b"again"[..], 1).unwrap(), b"again\n");
}

#[test]
fn http_response_is_visible_only_after_a_successful_entry() {
    let source = r#"use std.http

fn main()
  fails http.HttpError, InputError
  uses Http

  let path = try do http.target()
  let body = try do http.body()
  if path == "/bad"
    try do http.respond(status: 600, body: body, content_type: "text/plain")
  else
    if path == "/type"
      try do http.respond(status: 200, body: body, content_type: "text/plain\nX-Invalid: 1")
    else
      if path == "/none"
        discard 0
      else
        try do http.respond(status: 200, body: body, content_type: "text/plain")
        if path == "/fail"
          fail InputError
        if path == "/twice"
          try do http.respond(status: 200, body: body, content_type: "text/plain")
"#;
    let program = check(source).unwrap();
    let service = panda_lang::HttpService::new(&program).unwrap();
    assert!(Batch::new(&program).is_err());
    for path in ["/bad", "/none", "/twice", "/fail", "/type"] {
        let result = service.handle("GET", path, "private".to_owned());
        assert!(result.is_err(), "{path} {result:?}");
        let ok = service.handle("POST", "/ok", "🐼".to_owned()).unwrap();
        assert_eq!(ok.status, 200);
        assert_eq!(ok.body, "🐼");
    }
}

#[test]
fn http_capability_is_separate_from_outbound_network() {
    let service = r#"use std.http

fn main()
  fails http.HttpError
  uses Network

  discard try do http.method()
"#;
    assert_eq!(check(service).unwrap_err().code.0, "E0501");
    let extra = check(&service.replace("uses Network", "uses Network, Http")).unwrap();
    assert!(panda_lang::HttpService::new(&extra).is_err());
    for args in [
        &["serve", "--listen", "0.0.0.0:0"][..],
        &["serve", "--listen", "127.0.0.1:0", "--max-requests", "0"],
        &["serve", "--listen", "127.0.0.1:0", "--workers", "33"],
        &["serve", "--listen", "localhost:81"],
        &["serve"],
        &["batch", "--workers", "0"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_panda"))
            .args(args)
            .arg("examples/0.15/word_service")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?} {result:?}");
    }
}

#[test]
fn overlapping_text_search_stays_inside_the_worker_fuel_budget() {
    let pattern = format!("{}b", "a".repeat(1023));
    let program = batch(&format!(
        r#"fn main()
  fails InputError
  uses Console

  let line = try do read_stdin()
  if line.contains?("{pattern}")
    do print(1)
  else
    do print(0)
"#
    ));
    let run = "a".repeat(131072);
    let lines = format!("{run}\n{run}b\n");
    assert_eq!(program.execute(lines.as_bytes(), 2).unwrap(), b"0\n1\n");
}
