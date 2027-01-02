use super::*;

fn binding(temp: &Temp) -> PathBuf {
    let path = temp.0.join("adapter");
    fs::create_dir(&path).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("sdk/zlib");
    for name in ["Panda.pandai", "Panda.pandao"] {
        fs::copy(source.join(name), path.join(name)).unwrap();
    }
    path
}

#[test]
fn native_binding_requires_independent_identity_lifetime_and_cost_evidence() {
    use sha2::{Digest, Sha256};
    let temp = Temp::new();
    let path = binding(&temp);
    let app = temp.package("consumer", false);
    let load =
        |file: &str| serde_json::from_slice::<Value>(&fs::read(path.join(file)).unwrap()).unwrap();
    let api = load("Panda.pandai");
    let original = load("Panda.pandao");
    let lock = fs::read(app.join("Panda.lock")).unwrap();
    for (key, forgery, reason) in [
        ("/adapter", json!("custom"), "untrusted"),
        ("/library", json!("alternative"), "untrusted"),
        ("/symbols/compress/call", json!("other"), "untrusted"),
        ("/input/retained", json!(true), "retention"),
        ("/input/lifetime", Value::Null, "lifetime"),
        ("/output/owner", json!("other"), "ownership"),
        ("/output/commit", json!("always"), "isolation"),
        ("/effects", json!(["Network"]), "effects"),
        ("/forbids", json!(["HeapAlloc"]), "no-allocation"),
    ] {
        let mut plan = original.clone();
        *plan.pointer_mut(key).unwrap() = forgery;
        let bytes = serde_json::to_vec(&plan).unwrap();
        let mut view = api.clone();
        view["implementationSha256"] = json!(format!("{:x}", Sha256::digest(&bytes)));
        fs::write(
            path.join("Panda.pandai"),
            serde_json::to_vec(&view).unwrap(),
        )
        .unwrap();
        fs::write(path.join("Panda.pandao"), bytes).unwrap();
        let out = panda(&app, &["pkg", "add", "zlib", "--path", "../adapter"], 1);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(reason),
            "{key} {out:?}"
        );
        assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), lock);
    }
}

const PROGRAM: &str = r#"use zlib
use zlib.CompressionError

fn describe(reason: CompressionError) -> String
  match reason
    InvalidLevel -> "level"
    InvalidLength -> "length"
    OutputTooSmall -> "capacity"
    InvalidData -> "data"
    LibraryFailure -> "library"

fn main()
  fails CompressionError, Bounds
  uses Console

  let input = "熊猫🐼\0"
  let compressed = try zlib.compress(input.bytes(), level: 6)
  let restored = try zlib.decompress(compressed.view(), capacity: 11)
  do print(restored.length())
  for byte in restored
    do print(byte)

  let empty = try zlib.compress("".bytes(), level: -1)
  let decoded = try zlib.decompress(empty.view(), capacity: 0)
  do print(decoded.length())

  match zlib.compress(input.bytes(), level: 10)
    Err(error) -> do print(describe(error))
    Ok(_) -> do print("unexpected")
  match zlib.decompress(compressed.view(), capacity: 4)
    Err(error) -> do print(describe(error))
    Ok(_) -> do print("unexpected")
  match zlib.decompress(compressed.view(), capacity: -1)
    Err(error) -> do print(describe(error))
    Ok(_) -> do print("unexpected")
  match zlib.decompress(compressed.view(), capacity: 16777217)
    Err(error) -> do print(describe(error))
    Ok(_) -> do print("unexpected")
  match zlib.decompress("invalid".bytes(), capacity: 64)
    Err(error) -> do print(describe(error))
    Ok(_) -> do print("unexpected")

  let again = try zlib.decompress(compressed.view(), capacity: 64)
  do print(again.length())
  mut buf = Buffer[Byte](4, 0)
  try buf.set!(1, 255)
  match zlib.compress(try buf.view(1..3), level: -2)
    Err(error) -> do print(describe(error))
    Ok(_) -> do print("unexpected")
  do print(try buf.get(1).require(Bounds))
  let part = try zlib.compress(try buf.view(1..3), level: 0)
  let pair = try zlib.decompress(part.view(), capacity: 2)
  do print(try pair.get(0).require(Bounds))
  do print(try pair.get(1).require(Bounds))
"#;

fn app(temp: &Temp) -> PathBuf {
    binding(temp);
    let app = temp.package("consumer", false);
    fs::write(app.join("src/main.panda"), PROGRAM).unwrap();
    panda(&app, &["pkg", "add", "zlib", "--path", "../adapter"], 0);
    panda(&app, &["check", "--locked"], 0);
    app
}

#[test]
fn foreign_dependencies_are_visible_and_rejected_by_unsupported_hosts() {
    let temp = Temp::new();
    let app = app(&temp);
    let inspect = |name: &str| json_output(&app, &["inspect", name, "--json"], 0);
    let main = inspect("main");
    let req = &main["hostRequirements"];
    assert_eq!(req["effects"], json!(["Console"]));
    let native = &req["nativeLibraries"][0];
    assert!(req.get("foreignExecution").is_none());
    assert_eq!(native["name"], "zlib");
    assert_eq!(native["platforms"], json!(["macos", "linux"]));
    assert_eq!(
        native["symbols"],
        json!([
            "compress2",
            "compressBound",
            "uncompress2",
            "zlibCompileFlags",
            "zlibVersion"
        ])
    );
    let func = inspect("zlib.compress");
    let req = &func["hostRequirements"];
    assert_eq!(req["effects"], json!([]));
    assert_eq!(
        req["nativeLibraries"][0]["symbols"],
        json!([
            "compress2",
            "compressBound",
            "zlibCompileFlags",
            "zlibVersion"
        ])
    );
    assert!(
        inspect("describe")["hostRequirements"]
            .get("nativeLibraries")
            .is_none()
    );
    let path = app.join("result.wasm");
    fs::write(&path, b"prior").unwrap();
    for args in [
        &["run", "--locked"][..],
        &["build", "--locked", "-o", "result.wasm"],
        &["run", "--profile", "memory"],
        &["test"],
    ] {
        let out = panda(&app, args, 1);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("native zlib target"),
            "{out:?}"
        );
        assert!(out.stdout.is_empty());
    }
    let failure = json_output(&app, &["test", "--json"], 1);
    assert_eq!(failure["diagnostics"][0]["code"], "E0701");
    assert_eq!(
        failure["diagnostics"][0]["primary"]["startByte"],
        PROGRAM.find("zlib.compress").unwrap()
    );
    assert_eq!(fs::read(path).unwrap(), b"prior");
    let no_alloc = "use zlib\n\nfn encode(bytes: View[Byte]) -> Buffer[Byte]\n  fails zlib.CompressionError\n  forbids HeapAlloc\n\n  try zlib.compress(bytes, level: 1)\n";
    fs::write(app.join("src/main.panda"), no_alloc).unwrap();
    let diag = json_output(&app, &["check", "--json"], 1);
    assert_eq!(diag["diagnostics"][0]["code"], "E0806", "{diag}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn native_zlib_roundtrip_and_failure_isolation() {
    let temp = Temp::new();
    let app = app(&temp);
    panda(&app, &["fix", "--dry-run"], 0);
    panda(
        &app,
        &["build", "--locked", "--target", "native", "-o", "demo"],
        0,
    );
    let out = Command::new(app.join("demo")).output().unwrap();
    let mut expected = String::from("11\n");
    for n in "熊猫🐼\0".bytes() {
        expected.push_str(&format!("{n}\n"));
    }
    expected.push_str("0\nlevel\ncapacity\nlength\nlength\ndata\n11\nlevel\n255\n255\n0\n");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, expected.as_bytes());
    assert!(out.stderr.is_empty());
}

const METER: &str = include_str!("../fixtures/meter.pandao");
const METER_MAIN: &str = r#"use meter

fn main()
  fails NativeError
  uses Console, Native

  do print(try do meter.smaller(Int.min, than: 42))
  do print(try do meter.number())
  try do meter.confirm()
  for mode in [0, 1, 2, 3, 4, 0]
    match do meter.echo("熊🐼\0end", mode: mode)
      Ok(text) -> do print(text)
      Err(_) -> do print("failed")
"#;

fn bind_meter(temp: &Temp, plan: &str) -> PathBuf {
    let app = temp.package("client", false);
    fs::write(temp.0.join("meter.pandao"), plan).unwrap();
    panda(&temp.0, &["pkg", "bind", "meter.pandao", "-o", "meter"], 0);
    fs::write(app.join("src/main.panda"), METER_MAIN).unwrap();
    panda(&app, &["pkg", "add", "meter", "--path", "../meter"], 0);
    app
}

#[test]
fn bind_requires_an_object_plan_and_emits_the_interface_pair() {
    let temp = Temp::new();
    let root = &temp.0;
    let output = root.join("adapter");
    for file in ["meter.pndo", "meter.panda", "meter.pandai", "meter.PANDAO"] {
        fs::write(root.join(file), METER).unwrap();
        let result = panda(root, &["pkg", "bind", file, "-o", "adapter"], 1);
        assert!(String::from_utf8_lossy(&result.stderr).contains(".pandao"));
        assert!(!output.exists());
        fs::remove_file(root.join(file)).unwrap();
    }
    fs::write(root.join("meter.pandao"), METER).unwrap();
    panda(root, &["pkg", "bind", "meter.pandao", "-o", "adapter"], 0);
    assert_eq!(
        fs::read_to_string(output.join("Panda.pandao")).unwrap(),
        METER
    );
    assert!(output.join("Panda.pandai").is_file());
    assert!(output.join("adapter.c").is_file());
    assert_eq!(fs::read_dir(output).unwrap().count(), 3);
}

#[test]
fn c_binding_checks_visibility_permissions_labels_and_evidence() {
    let temp = Temp::new();
    let app = bind_meter(&temp, METER);
    let api = temp.0.join("meter/Panda.pandai");
    let before = fs::read(&api).unwrap();
    let adapter = temp.0.join("meter/adapter.c");
    let source = fs::read_to_string(&adapter).unwrap();
    assert!(source.contains("extern int64_t meter_min(int64_t, int64_t);"));
    panda(&temp.0, &["pkg", "bind", "meter.pandao", "-o", "meter"], 1);
    assert_eq!(fs::read(&api).unwrap(), before);
    let report = json_output(&app, &["inspect", "main", "--json", "--locked"], 0);
    let host = &report["hostRequirements"];
    assert_eq!(host["effects"], json!(["Console", "Native"]));
    assert_eq!(host["foreignBindings"].as_array().unwrap().len(), 4);
    assert_eq!(host["foreignBindings"][0]["symbol"], "meter_confirm");
    let execution = &host["foreignExecution"];
    assert_eq!(execution["default"]["mode"], "processAdapter");
    assert_eq!(execution["default"]["grantFlag"], "--allow-native");
    assert_eq!(execution["default"]["addressSpace"], "separate");
    assert_eq!(execution["default"]["osPermissions"], "hostUser");
    assert_eq!(execution["gui"]["eligible"], false);
    assert!(execution["gui"].get("mode").is_none());
    let main = app.join("src/main.panda");
    fs::write(
        &main,
        METER_MAIN.replace("smaller(Int.min", "smaller(value: Int.min"),
    )
    .unwrap();
    json_output(&app, &["check", "--locked", "--json"], 0);
    for (from, to, code) in [
        ("uses Console, Native", "uses Console", "E0501"),
        ("try do meter.number()", "try meter.number()", "E0502"),
        ("than: 42", "42", "E0307"),
        (
            "uses Console, Native",
            "uses Console, Native\n  forbids HeapAlloc",
            "E0806",
        ),
    ] {
        fs::write(&main, METER_MAIN.replace(from, to)).unwrap();
        let report = json_output(&app, &["check", "--locked", "--json"], 1);
        assert_eq!(report["diagnostics"][0]["code"], code, "{report}");
    }
    fs::write(&main, METER_MAIN).unwrap();
    let mut forged: Value = serde_json::from_slice(&before).unwrap();
    forged["symbols"]["meter.smaller"]["contract"]["effects"] = json!([]);
    fs::write(&api, serde_json::to_vec(&forged).unwrap()).unwrap();
    let error = panda(&app, &["check"], 1);
    assert!(String::from_utf8_lossy(&error.stderr).contains("does not match"));
}

#[test]
fn binding_plan_never_selects_implementation_code_or_linker_flags() {
    let temp = Temp::new();
    for plan in [
        METER.replace("meter_min", "meter_min();"),
        METER.replace("meter_min", "meter_echo"),
        METER.replace("meter_min", "main"),
        METER.replace("smaller", "main"),
        METER.replace("c-values-1", "other"),
        METER.replace("\"format\": 1", r#""format": 1, "flags": ["-o", "out"]"#),
        METER.replace("\"format\": 1", r#""format": 1, "executable": "adapter""#),
        METER.replace("\"mode\": \"direct\"", r#""mode": "direct", "effects": []"#),
        METER.replace("\"type\": \"Int\"", r#""type": "Pointer""#),
        METER.replace("\"label\": \"than\"", r#""label": "take""#),
        METER.replace("\"label\": \"value\"", r#""label": "_""#),
        METER.replace("\"label\": \"than\"", r#""label": "value""#),
        METER
            .replace(
                r#""label": "value""#,
                r#""label": "value", "labelRequired": true"#,
            )
            .replace(
                r#""label": "than", "labelRequired": true"#,
                r#""label": "than""#,
            ),
        METER.replace(r#""label": "than""#, r#""label": "than", "default": "1""#),
        METER.replace("\"returns\": \"Int\"", r#""returns": "String""#),
    ] {
        fs::write(temp.0.join("bad.pandao"), plan).unwrap();
        panda(&temp.0, &["pkg", "bind", "bad.pandao", "-o", "out"], 1);
        assert!(!temp.0.join("out").exists());
    }
}

#[cfg(unix)]
const METER_OUTPUT: &str = "-9223372036854775808\n9223372036854775807\n熊🐼\0end\nfailed\nfailed\nfailed\nfailed\n熊🐼\0end\n";

#[cfg(unix)]
fn build_adapter(root: &Path, folder: &str, fixture: &Path, name: &str) {
    let out = Command::new("cc")
        .current_dir(root)
        .args(["-std=c11", "-O2", "-Wall", "-Wextra", "-Werror"])
        .arg(format!("{folder}/adapter.c"))
        .arg(fixture)
        .args(["-o", name])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn c_adapter_preserves_foreign_names_and_moves_its_private_identifiers() {
    for (symbols, prefix) in [
        (
            ["pnd_min", "panda_min", "pnd_read", "PND_LIMIT"],
            "panda_bridge_",
        ),
        (
            [
                "panda_bridge_read",
                "panda_bridge_1_args",
                "panda_bridge_2_number",
                "panda_bridge_3_argv",
            ],
            "panda_bridge_4_",
        ),
        (["argc", "length", "number", "argv"], "panda_bridge_"),
    ] {
        let temp = Temp::new();
        let rename = |text: &str| {
            ["meter_min", "meter_echo", "meter_value", "meter_confirm"]
                .into_iter()
                .zip(symbols)
                .fold(text.to_owned(), |text, (from, to)| text.replace(from, to))
        };
        let plan = rename(METER);
        let app = bind_meter(&temp, &plan);
        let generated = fs::read_to_string(temp.0.join("meter/adapter.c")).unwrap();
        assert!(generated.contains(&format!("static int {prefix}read(")));
        panda(&temp.0, &["pkg", "bind", "meter.pandao", "-o", "again"], 0);
        assert_eq!(
            generated,
            fs::read_to_string(temp.0.join("again/adapter.c")).unwrap()
        );
        assert_eq!(
            fs::read_to_string(temp.0.join("meter/Panda.pandao")).unwrap(),
            plan
        );
        let report = json_output(&app, &["inspect", "main", "--json", "--locked"], 0);
        let bindings = report["hostRequirements"]["foreignBindings"]
            .as_array()
            .unwrap();
        for name in symbols {
            assert!(bindings.iter().any(|binding| binding["symbol"] == name));
            let function = format!(" {name}(");
            assert!(
                generated
                    .lines()
                    .any(|line| line.starts_with("extern ") && line.contains(&function))
            );
        }
        #[cfg(unix)]
        {
            let fixture = temp.0.join("meter.c");
            fs::write(&fixture, rename(include_str!("../fixtures/meter.c"))).unwrap();
            build_adapter(&temp.0, "meter", &fixture, "approved");
            let run = panda(
                &app,
                &["run", "--locked", "--allow-native", "../approved"],
                0,
            );
            assert_eq!(run.stdout, METER_OUTPUT.as_bytes());
        }
    }
}

#[cfg(unix)]
fn meter_adapters(temp: &Temp) -> PathBuf {
    let app = bind_meter(temp, METER);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/meter.c");
    build_adapter(&temp.0, "meter", &fixture, "approved");
    fs::write(temp.0.join("other.pandao"), METER.replace("0.1.0", "0.1.1")).unwrap();
    panda(&temp.0, &["pkg", "bind", "other.pandao", "-o", "other"], 0);
    build_adapter(&temp.0, "other", &fixture, "wrong");
    app
}

#[cfg(unix)]
#[test]
fn native_adapter_exit_during_a_write_is_recoverable() {
    let temp = Temp::new();
    let app = meter_adapters(&temp);
    // The mismatched adapter rejects its arguments before reading stdin.
    // A request larger than the pipe capacity forces a write after it exits.
    fs::write(
        app.join("src/main.panda"),
        r#"use meter
use std.text

fn main()
  fails text.TextError
  uses Console, Native

  let payload = try text.repeat("x", times: 2097152)
  match do meter.echo(payload, mode: 0)
    Ok(result) -> do print(result.bytes().length())
    Err(NativeError) -> do print("recovered")
"#,
    )
    .unwrap();
    panda(
        &app,
        &["build", "--locked", "--target", "native", "-o", "client"],
        0,
    );
    for (adapter, expected) in [("../approved", "2097152\n"), ("../wrong", "recovered\n")] {
        let out = Command::new(app.join("client"))
            .current_dir(&app)
            .args(["--allow-native", adapter])
            .output()
            .unwrap();
        assert!(out.status.success(), "{adapter}: {out:?}");
        assert_eq!(out.stdout, expected.as_bytes());
        assert!(out.stderr.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn c_value_adapter_isolates_failures_in_all_hosts() {
    let temp = Temp::new();
    let app = meter_adapters(&temp);
    // Inputs to a consumer build are exactly the validated interface and plan.
    fs::remove_file(temp.0.join("meter/adapter.c")).unwrap();
    panda(&app, &["build", "--locked", "-o", "client.wasm"], 0);
    panda(
        &app,
        &["build", "--locked", "--target", "native", "-o", "client"],
        0,
    );
    let mut embedded = Command::new(env!("CARGO_BIN_EXE_panda"));
    embedded.args(["run", ".", "--locked"]);
    let mut node = Command::new("node");
    node.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
        .arg("client.wasm");
    for command in [embedded, node, Command::new(app.join("client"))] {
        for grant in [None, Some("../wrong"), Some("../approved")] {
            let mut run = Command::new(command.get_program());
            run.current_dir(&app).args(command.get_args());
            if let Some(file) = grant {
                run.args(["--allow-native", file]);
            }
            let out = run.output().unwrap();
            if grant == Some("../approved") {
                assert!(out.status.success(), "{out:?}");
                assert_eq!(out.stdout, METER_OUTPUT.as_bytes());
                assert!(out.stderr.is_empty());
            } else {
                assert_eq!(out.status.code(), Some(1), "{out:?}");
                assert!(out.stdout.is_empty());
                assert!(String::from_utf8_lossy(&out.stderr).contains("main failed: NativeError"));
            }
        }
    }
}
