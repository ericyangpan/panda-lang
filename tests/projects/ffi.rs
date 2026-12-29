use super::*;

fn binding(temp: &Temp) -> PathBuf {
    let path = temp.0.join("adapter");
    fs::create_dir(&path).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("sdk/zlib");
    for name in ["Panda.pndi", "Panda.pndo"] {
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
    let api = load("Panda.pndi");
    let original = load("Panda.pndo");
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
        fs::write(path.join("Panda.pndi"), serde_json::to_vec(&view).unwrap()).unwrap();
        fs::write(path.join("Panda.pndo"), bytes).unwrap();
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

fn describe(_ reason: CompressionError) -> String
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
    fs::write(app.join("src/main.pnd"), PROGRAM).unwrap();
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
    let no_alloc = "use zlib\n\nfn encode(_ bytes: View[Byte]) -> Buffer[Byte]\n  fails zlib.CompressionError\n  forbids HeapAlloc\n\n  try zlib.compress(bytes, level: 1)\n";
    fs::write(app.join("src/main.pnd"), no_alloc).unwrap();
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
