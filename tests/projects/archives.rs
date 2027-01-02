//! A producer can be deleted before the consumer is even created.
use super::*;

const VAULT: &str = r#"## A balance has an opaque representation.
pub type Balance
  pub label: String
  secret: Int

fn adjust(hidden: Int) -> Int
  fails Overflow

  try (hidden + 1)

extend type Balance
  pub fn open(label: String, value amount: Int) -> Balance
    fails Overflow

    Balance(label: label, secret: try adjust(amount))

extend Balance
  ## The adjusted amount.
  pub fn amount() -> Int => @secret
"#;

const READ: &str = r#"use vault.Balance
use vault.math.square

fn main()
  fails Overflow
  uses Console

  let account = try Balance.open(label: "Ada", value: 11)
  do print(account.label)
  do print(try square(account.amount()))
"#;

fn library(temp: &Temp) -> PathBuf {
    let lib = temp.package("vault", true);
    fs::write(lib.join("src/balance.panda"), VAULT).unwrap();
    lib
}

fn pack(lib: &Path, output: &str) {
    panda(lib, &["pkg", "pack", "-o", output], 0);
}

#[test]
fn precompiled_library_has_checked_public_view_and_relocatable_code() {
    let temp = Temp::new();
    let lib = library(&temp);
    let docs = json_output(&lib, &["doc", "--json", "--locked"], 0);
    pack(&lib, "../one");
    pack(&lib, "../two");
    let bundle = temp.0.join("one");
    for file in ["Panda.pandai", "Panda.pandao"] {
        let bytes = fs::read(bundle.join(file)).unwrap();
        assert_eq!(bytes, fs::read(temp.0.join("two").join(file)).unwrap());
        let payload = String::from_utf8(bytes).unwrap();
        for hidden in [
            "secret",
            "adjust\"",
            "hidden",
            "amount: Int",
            "balance.panda",
            "test_square",
        ] {
            assert!(!payload.contains(hidden), "{file} exposed {hidden}");
        }
    }
    let view: Value =
        serde_json::from_slice(&fs::read(bundle.join("Panda.pandai")).unwrap()).unwrap();
    assert_eq!(view["format"], 1);
    assert_eq!(view["package"], "vault");
    assert_eq!(view["version"], "0.1.0");
    assert_eq!(view["target"], "panda-pil");
    for symbol in docs["symbols"].as_array().unwrap() {
        let public = &view["symbols"][symbol["name"].as_str().unwrap()];
        assert_eq!(public["contract"], symbol["contract"]);
        assert_eq!(public["documentation"], symbol["documentation"]);
    }
    assert_eq!(fs::read_dir(&bundle).unwrap().count(), 2);
    fs::remove_dir_all(&lib).unwrap();
    let app = temp.package("demo", false);
    fs::write(app.join("src/main.panda"), READ).unwrap();
    panda(&app, &["pkg", "add", "vault", "--path", "../one"], 0);
    panda(&app, &["verify"], 0);
    let symbol = json_output(&app, &["inspect", "vault.Balance", "--json"], 0);
    assert_eq!(
        symbol["symbol"]["contract"]["fields"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        symbol["symbol"]["documentation"],
        "A balance has an opaque representation."
    );
    assert!(
        symbol["symbol"]["location"]["file"]
            .as_str()
            .unwrap()
            .ends_with("Panda.pandai")
    );
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"Ada\n144\n");
    panda(&app, &["build", "--locked", "-o", "linked.wasm"], 0);
    let node = Command::new("node")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
        .arg(app.join("linked.wasm"))
        .output()
        .unwrap();
    assert!(node.status.success(), "{node:?}");
    assert_eq!(node.stdout, b"Ada\n144\n");
    panda(&app, &["build", "--locked", "--target", "native"], 0);
    let native = Command::new(
        app.join("target/native/demo")
            .with_extension(std::env::consts::EXE_EXTENSION),
    )
    .output()
    .unwrap();
    assert!(native.status.success(), "{native:?}");
    assert_eq!(native.stdout, b"Ada\n144\n");
    for bad in [
        READ.replace("account.amount()", "account.secret"),
        READ.replace("account.amount()", "account.opaque_slot_1"),
        READ.replace("value: 11", "amount: 11"),
        READ.replace(
            "try Balance.open(label: \"Ada\", value: 11)",
            "Balance(label: \"Ada\", secret: 11)",
        ),
        READ.replace("use vault.Balance", "use vault.Balance\nuse vault.adjust"),
    ] {
        fs::write(app.join("src/main.panda"), bad).unwrap();
        json_output(&app, &["check", "--locked", "--json"], 1);
    }
}

fn read_json(file: &Path) -> Value {
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}

#[test]
fn precompiled_resolution_rejects_incompatible_and_invalid_artifacts_before_publication() {
    use sha2::{Digest, Sha256};
    let temp = Temp::new();
    let lib = library(&temp);
    pack(&lib, "../bin");
    let api = temp.0.join("bin/Panda.pandai");
    let body = temp.0.join("bin/Panda.pandao");
    let view = read_json(&api);
    let object = read_json(&body);
    let original = fs::read(&body).unwrap();
    let app = temp.package("demo", false);
    let attempt = |message: &str| {
        let manifest = fs::read(app.join("Panda.toml")).unwrap();
        let lock = fs::read(app.join("Panda.lock")).unwrap();
        let out = panda(&app, &["pkg", "add", "vault", "--path", "../bin"], 1);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(message),
            "{message}: {out:?}"
        );
        assert_eq!(manifest, fs::read(app.join("Panda.toml")).unwrap());
        assert_eq!(lock, fs::read(app.join("Panda.lock")).unwrap());
    };
    fs::remove_file(&body).unwrap();
    attempt("missing library implementation");
    fs::write(&body, &original).unwrap();
    fs::remove_file(&api).unwrap();
    attempt("missing library interface");
    for (key, bad, reason) in [
        ("target", json!("wasm32"), "target"),
        ("abi", json!("other"), "ABI"),
        ("compiler", json!("0.0.0"), "compiler"),
        ("format", json!(42), "format"),
        ("implementationSha256", json!("invalid"), "checksum"),
    ] {
        let mut altered = view.clone();
        altered[key] = bad;
        fs::write(&api, serde_json::to_vec(&altered).unwrap()).unwrap();
        attempt(reason);
    }
    let mut stale = view.clone();
    stale["symbols"]["vault.Balance.open"]["contract"]["parameters"][1]["name"] =
        json!("new_label");
    fs::write(&api, serde_json::to_vec(&stale).unwrap()).unwrap();
    attempt("stale public contract");
    let replace_code = |code: &Value| {
        let serialized = serde_json::to_vec(code).unwrap();
        let mut matching = view.clone();
        matching["implementationSha256"] = json!(format!("{:x}", Sha256::digest(&serialized)));
        fs::write(&api, serde_json::to_vec(&matching).unwrap()).unwrap();
        fs::write(&body, serialized).unwrap();
    };
    let mut bad = object.clone();
    bad["code"]["functions"][0]["body"][0]["ty"] = json!("Bool");
    replace_code(&bad);
    attempt("invalid portable PIL instruction or type");
    let mut bad = object.clone();
    bad["code"]["functions"][0]["body"][0]["op"] = json!({"Call":[99999,[]]});
    replace_code(&bad);
    attempt("invalid portable PIL");
    let mut bad = object.clone();
    bad["code"]["functions"][0]["body"][0]["op"] = json!({"Load":1234});
    replace_code(&bad);
    attempt("unknown");
    let mut bad = object.clone();
    bad["code"]["functions"][0]["body"] = json!([]);
    replace_code(&bad);
    attempt("invalid portable PIL");
    let mut bad = object.clone();
    bad["code"]["functions"][0]["fails"] = json!([99999]);
    replace_code(&bad);
    attempt("invalid portable PIL");
    let mut bad = object.clone();
    bad["code"]["functions"][0]["writable_locals"] = json!([99999]);
    replace_code(&bad);
    attempt("invalid portable PIL");
    let mut bad = object.clone();
    bad["code"]["functions"][0]["body"][0]["op"] = json!({"Variant":0});
    replace_code(&bad);
    attempt("invalid portable PIL");
    let mut bad = object.clone();
    bad["code"]["functions"][0]["effects"] = json!(["Network"]);
    replace_code(&bad);
    attempt("invalid portable PIL");
    let mut bad = object.clone();
    bad["code"]["functions"][0]["body"][0]["op"] = json!({"CallNative":["anything"]});
    replace_code(&bad);
    attempt("unknown variant");
    replace_code(&object);
    panda(&app, &["pkg", "add", "vault", "--path", "../bin"], 0);
}

#[test]
fn implementation_changes_invalidate_locks_and_preserve_api_identity() {
    let temp = Temp::new();
    let lib = library(&temp);
    let source = lib.join("src/balance.panda");
    pack(&lib, "../bin");
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    fs::write(&main, READ).unwrap();
    panda(&app, &["pkg", "add", "vault", "--path", "../bin"], 0);
    let base = temp.0.join("bin");
    let view = read_json(&base.join("Panda.pandai"));
    let code = fs::read(base.join("Panda.pandao")).unwrap();
    fs::write(
        &source,
        VAULT.replace("opaque representation", "private representation"),
    )
    .unwrap();
    pack(&lib, "../documented");
    assert_eq!(
        code,
        fs::read(temp.0.join("documented/Panda.pandao")).unwrap()
    );
    fs::write(&source, VAULT.replace("hidden + 1", "hidden + 2")).unwrap();
    pack(&lib, "../updated");
    let updated = temp.0.join("updated");
    let after = read_json(&updated.join("Panda.pandai"));
    assert_eq!(after["symbols"], view["symbols"]);
    assert_ne!(after["implementationSha256"], view["implementationSha256"]);
    panda(&lib, &["pkg", "pack", "-o", "../bin"], 1);
    assert_eq!(code, fs::read(base.join("Panda.pandao")).unwrap());
    let artifact = app.join("a.wasm");
    panda(&app, &["build", "--locked", "-o", "a.wasm"], 0);
    let before = fs::read(&artifact).unwrap();
    for name in ["Panda.pandai", "Panda.pandao"] {
        fs::copy(updated.join(name), base.join(name)).unwrap();
    }
    panda(&app, &["build", "--locked", "-o", "a.wasm"], 1);
    assert_eq!(before, fs::read(&artifact).unwrap());
    panda(&app, &["pkg", "lock"], 0);
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"Ada\n169\n");
    let fresh = temp.package("clean", false);
    fs::write(fresh.join("src/main.panda"), READ).unwrap();
    panda(&fresh, &["pkg", "add", "vault", "--path", "../vault"], 0);
    assert_eq!(panda(&fresh, &["run", "--locked"], 0).stdout, b"Ada\n169\n");
    for name in ["../bin/Panda.pandai", "../bin/Panda.pandao"] {
        let content = fs::read(app.join(name)).unwrap();
        panda(&app, &["build", "--locked", "-o", name], 1);
        assert_eq!(fs::read(app.join(name)).unwrap(), content);
    }
}

#[test]
fn validator_comparison_marks_package_level_evidence_without_private_names() {
    let temp = Temp::new();
    let lib = temp.package("rules", true);
    let source = lib.join("src/level.panda");
    let code = "fn enough?(n: Int) => n >= 18\n\npub fn allow?(n: Int) => enough?(n)\n";
    for (name, body) in [
        ("../one", code.to_owned()),
        ("../same", format!("# comment\n{code}")),
        ("../two", code.replace(">=", ">")),
    ] {
        fs::write(&source, body).unwrap();
        pack(&lib, name);
    }
    let consumer = |name: &str, path: &str| {
        let app = temp.package(name, false);
        rename_package(&app, "demo");
        fs::write(
            app.join("src/main.panda"),
            "use rules.allow?\n\npub type Age = Int where valid?(@)\n\nfn valid?(n: Int) => allow?(n)\n"
        ).unwrap();
        panda(&app, &["pkg", "add", "rules", "--path", path], 0);
        app
    };
    consumer("old", "../one");
    let same = consumer("comments", "../same");
    let new = consumer("current", "../two");
    let diff = |app: &Path| json_output(app, &["diff", "../old", "--locked", "--json"], 0);
    assert_eq!(diff(&same)["changes"], json!([]));
    let report = diff(&new);
    assert_eq!(report["checked"], true, "{report}");
    assert_eq!(report["changes"][0]["name"], "demo.Age", "{report}");
    let changes = report["changes"][0]["validatorChanges"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["name"], "rules.allow?");
    assert_eq!(changes[0]["evidence"], "package");
    assert!(!report.to_string().contains("enough?"));
    assert!(!report.to_string().contains("$fn"));
}

#[test]
fn portable_methods_keep_argument_modes_atomicity_defaults_and_authority() {
    let temp = Temp::new();
    let lib = temp.package("counter", true);
    let source = r#"pub type Counter
  pub init
  pub label: String = "count"
  mut value: Int = 0

extend Counter
  pub fn increment!(amount: Int)
    fails Overflow

    let before = @label
    @value = try (@value + amount)
    discard before

  pub fn current() -> Int
    forbids HeapAlloc

    @value

pub fn show(data: Counter)
  uses Console

  do print(data.label)
  do print(data.current())
  do print(data.current() > 0)
"#;
    fs::write(lib.join("src/counter.panda"), source).unwrap();
    pack(&lib, "../pack");
    let app = temp.package("reader", false);
    let program = r#"use counter
  Counter
  show

fn main()
  fails Overflow
  uses Console

  mut a = Counter()
  try a.increment!(10)
  let copy = a
  match a.increment!(Int.max)
    Err(_) -> do show(a)
    Ok(_) -> do print("unexpected")
  do print(copy.current())
"#;
    let file = app.join("src/main.panda");
    fs::write(&file, program).unwrap();
    panda(&app, &["pkg", "add", "counter", "--path", "../pack"], 0);
    assert_eq!(
        panda(&app, &["run", "--locked"], 0).stdout,
        b"count\n10\ntrue\n10\n"
    );
    let info = json_output(&app, &["inspect", "counter.show", "--json"], 0);
    assert_eq!(info["hostRequirements"]["effects"], json!(["Console"]));
    assert_eq!(
        json_output(&app, &["inspect", "counter.Counter.current", "--json"], 0)["symbol"]["contract"]
            ["forbids"],
        json!(["HeapAlloc"])
    );
    for bad in [
        program.replace("mut a", "let a"),
        program.replace("do show(a)", "show(a)"),
        program.replace("  uses Console\n", ""),
        program.replace("Counter()", "Counter(value: 100)"),
        program.replace("a.increment!(10)", "a.increment!(other: 10)"),
    ] {
        fs::write(&file, bad).unwrap();
        json_output(&app, &["check", "--json"], 1);
    }
}

#[test]
fn pack_requires_a_locked_supported_library_and_never_merges_outputs() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let out = "../output";
    let reject = |lib: &Path| {
        let rejected = panda(lib, &["pkg", "pack", "-o", out], 1);
        assert!(!rejected.stderr.is_empty());
        assert!(!temp.0.join("output").exists());
    };
    reject(&app);
    let lib = library(&temp);
    let extra = lib.join("src/extra.panda");
    fs::write(&extra, "pub fn id[T](item: T) -> T => item\n").unwrap();
    reject(&lib);
    fs::remove_file(&extra).unwrap();
    fs::remove_file(lib.join("Panda.lock")).unwrap();
    reject(&lib);
    panda(&lib, &["pkg", "lock"], 0);
    pack(&lib, out);
    let destination = temp.0.join("output");
    fs::copy(lib.join("Panda.toml"), destination.join("Panda.toml")).unwrap();
    let err = panda(&app, &["pkg", "add", "vault", "--path", out], 1);
    assert!(String::from_utf8_lossy(&err.stderr).contains("cannot mix"));
}

#[test]
fn portable_derivation_retains_wire_contracts_and_reports_downstream_changes() {
    let temp = Temp::new();
    let lib = temp.package("wire", true);
    let config = r#"use std.json

pub type Endpoint
  pub init
  pub host: String
  pub port: Int = 8080

extend type Endpoint as json.Decodable
  derive

extend Endpoint as json.Encodable
  derive
"#;
    let decl = lib.join("src/config.panda");
    fs::write(&decl, config).unwrap();
    pack(&lib, "../v1");
    let view = read_json(&temp.0.join("v1/Panda.pandai"));
    let sym = "wire.Endpoint as std.json.Decodable";
    assert_eq!(
        view["symbols"][sym]["contract"]["wireFields"][1]["default"],
        "8080"
    );
    assert!(
        view["symbols"]
            .as_object()
            .unwrap()
            .keys()
            .all(|id| id.starts_with("wire."))
    );
    fs::write(&decl, config.replace("8080", "443")).unwrap();
    pack(&lib, "../v2");
    let app = temp.package("demo", false);
    let old = temp.package("old", false);
    rename_package(&old, "demo");
    for (dir, dep, expected) in [(&app, "../v2", "443"), (&old, "../v1", "8080")] {
        let src = r#"use std.json
use wire.Endpoint

fn main()
  fails json.DecodeError, json.EncodeError
  uses Console

  let config = try json.decode[Endpoint]("{\"host\":\"local\"}")
  do print(try json.encode(config))
"#;
        fs::write(dir.join("src/main.panda"), src).unwrap();
        panda(dir, &["pkg", "add", "wire", "--path", dep], 0);
        let answer = panda(dir, &["run", "--locked"], 0);
        assert_eq!(
            answer.stdout,
            format!("{{\"host\":\"local\",\"port\":{expected}}}\n").as_bytes()
        );
        panda(dir, &["verify"], 0);
    }
    let delta = json_output(&app, &["diff", "../old", "--json"], 0);
    assert!(
        delta["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == sym)
    );
    let fresh = temp.package("source", false);
    fs::copy(app.join("src/main.panda"), fresh.join("src/main.panda")).unwrap();
    panda(&fresh, &["pkg", "add", "wire", "--path", "../wire"], 0);
    assert_eq!(
        panda(&app, &["run", "--locked"], 0).stdout,
        panda(&fresh, &["run", "--locked"], 0).stdout
    );
}

#[test]
fn library_upgrade_reports_public_labels_and_transitive_effects_at_call_sites() {
    let temp = Temp::new();
    let lib = temp.package("sensor", true);
    let file = lib.join("src/reading.panda");
    let pure =
        "fn echo(n: Int) -> Int => n\n\npub fn read(from sample: Int) -> Int => echo(sample)\n";
    fs::write(&file, pure).unwrap();
    pack(&lib, "../old_bin");
    fs::write(&file, pure.replace("from sample", "at sample")).unwrap();
    pack(&lib, "../new_label");
    let logged = r#"fn echo(n: Int) -> Int
  uses Console

  do print(n)
  n

pub fn read(from sample: Int) -> Int
  uses Console

  do echo(sample)
"#;
    fs::write(&file, logged).unwrap();
    pack(&lib, "../logged");
    let main = "use sensor.read\n\nfn probe() -> Int => read(from: 23)\n\nfn main()\n  uses Console\n\n  do print(probe())\n";
    let consumer = |id: &str, path: &str| {
        let dir = temp.package(id, false);
        rename_package(&dir, "demo");
        fs::write(dir.join("src/main.panda"), main).unwrap();
        panda(&dir, &["pkg", "add", "sensor", "--path", path], 0);
        dir
    };
    let old = consumer("old", "../old_bin");
    assert_eq!(panda(&old, &["run", "--locked"], 0).stdout, b"23\n");
    let changed = consumer("label", "../new_label");
    json_output(&changed, &["check", "--json", "--locked"], 1);
    let report = json_output(&changed, &["diff", "../old", "--json", "--locked"], 0);
    assert_eq!(report["checked"], false);
    let delta = &report["changes"][0];
    assert_eq!(delta["name"], "sensor.read", "{report}");
    assert_eq!(delta["before"]["parameters"][0]["name"], "from");
    assert_eq!(delta["after"]["parameters"][0]["name"], "at");
    assert_eq!(delta["affected"], json!(["demo.main", "demo.probe"]));
    fs::write(changed.join("src/main.panda"), main.replace("from:", "at:")).unwrap();
    assert_eq!(panda(&changed, &["run", "--locked"], 0).stdout, b"23\n");

    let app = consumer("updated", "../logged");
    let new = consumer("fresh", "../sensor");
    let report = json_output(
        &app,
        &["diff", "../old", "--effects", "--json", "--locked"],
        0,
    );
    assert_eq!(report["checked"], false);
    let delta = &report["changes"][0];
    assert_eq!(delta["name"], "sensor.read", "{report}");
    assert_eq!(delta["addedEffects"], json!(["Console"]));
    assert_eq!(delta["affected"], json!(["demo.main", "demo.probe"]));
    let migrated = main
        .replace(" => read(", "\n  uses Console\n\n  do read(")
        .replace("print(probe())", "print(do probe())");
    for dir in [&app, &new] {
        fs::write(dir.join("src/main.panda"), &migrated).unwrap();
        panda(dir, &["verify"], 0);
        assert_eq!(panda(dir, &["run", "--locked"], 0).stdout, b"23\n23\n");
        let view = json_output(dir, &["inspect", "probe", "--json"], 0);
        assert_eq!(view["hostRequirements"]["effects"], json!(["Console"]));
    }
}

fn precompile_example(version: &str, lib: &str, app: &str, stdout: &str) -> (Temp, PathBuf) {
    let temp = Temp::new();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(version);
    for package in [lib, app] {
        let src = fixtures.join(package);
        let dst = temp.0.join(package);
        copy_sources(&src.join("src"), &dst.join("src"));
        for name in ["Panda.toml", "Panda.lock"] {
            fs::copy(src.join(name), dst.join(name)).unwrap();
        }
    }
    let producer = temp.0.join(lib);
    let consumer = temp.0.join(app);
    assert_eq!(
        panda(&consumer, &["run", "--locked"], 0).stdout,
        stdout.as_bytes()
    );
    pack(&producer, "../dist");
    fs::remove_dir_all(&producer).unwrap();
    fs::rename(temp.0.join("dist"), &producer).unwrap();
    panda(&consumer, &["check", "--locked"], 1);
    panda(&consumer, &["pkg", "lock"], 0);
    panda(&consumer, &["verify"], 0);
    assert_eq!(
        panda(&consumer, &["run", "--locked"], 0).stdout,
        stdout.as_bytes()
    );
    (temp, consumer)
}

#[test]
fn custom_failure_tags_survive_without_the_calibration_source() {
    let (_temp, consumer) = precompile_example(
        "0.4",
        "calibration",
        "report",
        "42\n1\n-2\n7\n9223372036854775807\n-1\n-5\n",
    );
    let output = json_output(
        &consumer,
        &["inspect", "calibration.sensor.ReadingError", "--json"],
        0,
    );
    assert_eq!(
        output["symbol"]["contract"]["variants"],
        json!(["Negative"])
    );
}

#[test]
fn package_calls_in_the_bank_library_preserve_private_access() {
    let (temp, consumer) = precompile_example("0.6", "bank", "statement", "小熊猫\n0\n120\nCNY\n");
    for file in ["Panda.pandai", "Panda.pandao"] {
        let content = fs::read_to_string(temp.0.join("bank").join(file)).unwrap();
        assert!(!content.contains("\"balance\"") && !content.contains("\"current\""));
    }
    let file = consumer.join("src/application.panda");
    let source = fs::read_to_string(&file).unwrap();
    for bad in ["account.current()", "account.balance"] {
        fs::write(&file, source.replace("current.amount", bad)).unwrap();
        json_output(&consumer, &["check", "--json", "--locked"], 1);
    }
}

#[test]
fn relocatable_enums_keep_their_identity_after_the_consumers_tags() {
    let temp = Temp::new();
    let lib = temp.package("signal", true);
    fs::create_dir_all(lib.join("src/levels")).unwrap();
    fs::write(
        lib.join("src/levels/state.panda"),
        r#"pub type State
  Ready
  Waiting

pkg fn describe(state: State) -> Int
  match state
    Waiting -> 1
    Ready -> 2
"#,
    )
    .unwrap();
    fs::write(
        lib.join("src/public.panda"),
        r#"use levels.State
use levels.describe

pub type Problem
  Stopped
  BadMode

pub fn evaluate(state: State) -> Int
  fails Problem

  let n = describe(state)
  if n == 1
    fail Stopped
  n

pub fn default_state() -> State => Ready
"#,
    )
    .unwrap();
    pack(&lib, "../obj");
    fs::remove_dir_all(&lib).unwrap();
    let app = temp.package("app", false);
    let program = r#"use signal.Problem
use signal.levels.State
use signal.evaluate
use signal.default_state

type Local
  Red
  Green

fn main()
  fails Problem
  uses Console

  match evaluate(Waiting)
    Ok(_) -> do print(0)
    Err(problem) ->
      match problem
        Stopped -> do print(1)
        BadMode -> do print(0)
  do print(try evaluate(default_state()))
"#;
    fs::write(app.join("src/main.panda"), program).unwrap();
    panda(&app, &["pkg", "add", "signal", "--path", "../obj"], 0);
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"1\n2\n");
    fs::write(
        app.join("src/main.panda"),
        program.replace("evaluate(Waiting)", "evaluate(Red)"),
    )
    .unwrap();
    json_output(&app, &["check", "--json", "--locked"], 1);
}

#[test]
fn hard_links_to_precompiled_inputs_cannot_be_outputs() {
    let temp = Temp::new();
    pack(&library(&temp), "../bin");
    let app = temp.package("demo", false);
    fs::write(app.join("src/main.panda"), READ).unwrap();
    edit_dependency(&app, "vault", Some(("../bin", "*"))).unwrap();
    for name in ["Panda.pandao", "Panda.pandai"] {
        let input = temp.0.join("bin").join(name);
        let alias = app.join("report");
        fs::hard_link(&input, &alias).unwrap();
        for cmd in ["build", "doc"] {
            panda(&app, &[cmd, "--locked", "-o", "report"], 1);
            assert!(same_file::is_same_file(&input, &alias).unwrap());
        }
        fs::remove_file(alias).unwrap();
    }
}

#[test]
fn source_pack_moves_the_entire_checked_graph_and_rebuilds_identical_wasm() {
    let temp = Temp::new();
    let lib = library(&temp);
    pack(&lib, "../compiled");
    let mid = temp.package("mid", true);
    let app = temp.package("demo", false);
    fs::write(
        mid.join("src/data.panda"),
        "use vault.math.square\n\npub fn amount() -> Int\n  fails Overflow\n\n  try square(11)\n",
    )
    .unwrap();
    edit_dependency(&mid, "vault", Some(("../compiled", "^0.1"))).unwrap();
    edit_dependency(&app, "mid", Some(("../mid", "*"))).unwrap();
    edit_dependency(&app, "vault", Some(("../compiled", "=0.1.0"))).unwrap();
    fs::write(app.join("src/main.panda"), "use mid.amount\nuse vault.math.square\n\nfn main()\n  fails Overflow\n  uses Console\n\n  do print(try square(try amount()))\n").unwrap();
    fs::write(app.join("src/private.txt"), "do not distribute").unwrap();
    fs::write(mid.join(".env"), "secret").unwrap();
    panda(&app, &["build", "--locked", "-o", "original.wasm"], 0);
    let expected = fs::read(app.join("original.wasm")).unwrap();
    panda(&app, &["pkg", "pack", "--source", "-o", "../bundle"], 0);
    let bundle = temp.0.join("bundle");
    assert!(!bundle.join("src/private.txt").exists());
    assert!(!bundle.join("deps/mid/.env").exists());
    assert!(!bundle.join("original.wasm").exists());
    assert!(bundle.join("deps/vault/Panda.pandai").is_file());
    assert!(bundle.join("deps/mid/src/math/square.panda").is_file());
    assert!(bundle.join("src/math/square_test.panda").is_file());
    assert!(bundle.join("deps/mid/src/math/square_test.panda").is_file());
    assert_eq!(
        fs::read(bundle.join("Panda.lock")).unwrap(),
        fs::read(app.join("Panda.lock")).unwrap()
    );
    for dir in [app, mid, lib, temp.0.join("compiled")] {
        fs::remove_dir_all(dir).unwrap();
    }
    let moved = temp.0.join("moved");
    fs::rename(bundle, &moved).unwrap();
    panda(&moved, &["verify"], 0);
    panda(&moved, &["build", "--locked", "-o", "copy.wasm"], 0);
    assert_eq!(fs::read(moved.join("copy.wasm")).unwrap(), expected);
    assert_eq!(panda(&moved, &["run", "--locked"], 0).stdout, b"14641\n");
}

#[test]
fn source_pack_needs_a_current_lock_and_an_unused_destination_outside_src() {
    let temp = Temp::new();
    let lib = library(&temp);
    let export = |out: &str| panda(&lib, &["pkg", "pack", "--source", "-o", out], 1);
    for out in ["src/copy", "src/math/copy", "Panda.pandai", "src", "target"] {
        export(out);
    }
    assert!(!lib.join("src/copy").exists());
    assert!(!lib.join("src/math/copy").exists());
    assert!(!lib.join("target").exists());
    panda(&lib, &["pkg", "pack", "--source", "-o", "../copy"], 0);
    let output = temp.0.join("copy/src/balance.panda");
    fs::write(&output, "mine").unwrap();
    export("../copy");
    assert_eq!(fs::read_to_string(output).unwrap(), "mine");
    fs::remove_file(lib.join("Panda.lock")).unwrap();
    export("../stale");
    assert!(!temp.0.join("stale").exists());
    panda(&lib, &["pkg", "lock"], 0);
    fs::write(lib.join("src/balance.panda"), "bad").unwrap();
    export("../broken");
    assert!(!temp.0.join("broken").exists());
}

#[test]
fn portable_parameter_defaults_survive_removal_of_their_defining_sources() {
    let temp = Temp::new();
    let lib = temp.package("delay", true);
    let api = r#"const interval = 15

pub fn wait(base: Int, step: Int = 1, *, timeout delay_ms: Int = interval * 2) -> Int
  delay_ms

pub fn ratio(*, factor: Float = 2) -> Float => factor

pub fn caption(*, text: String = "ready") -> String => text
"#;
    fs::write(lib.join("src/api.panda"), api).unwrap();
    pack(&lib, "../dist");
    for name in ["Panda.pandai", "Panda.pandao"] {
        let published = fs::read_to_string(temp.0.join("dist").join(name)).unwrap();
        for private in ["interval", "delay_ms"] {
            assert!(!published.contains(private), "{name} exposed {private}");
        }
    }
    fs::remove_dir_all(&lib).unwrap();
    let app = temp.package("client", false);
    let source = r#"use delay

const interval = 800

fn main()
  uses Console

  do print(delay.wait(1))
  do print(delay.wait(base: 2, timeout: 60))
  do print(delay.ratio() == 2.0)
  do print(delay.caption())
"#;
    let file = app.join("src/main.panda");
    fs::write(&file, source).unwrap();
    panda(&app, &["pkg", "add", "delay", "--path", "../dist"], 0);
    assert_eq!(
        panda(&app, &["run", "--locked"], 0).stdout,
        b"30\n60\ntrue\nready\n"
    );
    let inspect = json_output(&app, &["inspect", "delay.wait", "--json"], 0);
    let params = &inspect["symbol"]["contract"]["parameters"];
    assert_eq!(params[0]["labelRequired"], false);
    assert!(params[0].get("default").is_none());
    assert_eq!(params[1]["default"], "1");
    assert_eq!(params[2]["name"], "timeout");
    assert_eq!(params[2]["labelRequired"], true);
    assert_eq!(params[2]["default"], "30");
    let inspect = panda(&app, &["inspect", "delay.wait"], 0);
    assert!(
        String::from_utf8(inspect.stdout)
            .unwrap()
            .contains("base: Int, step: Int = 1, *, timeout: Int = 30")
    );
    for bad in ["2, 3, 60", "2, delay_ms: 60", "2, timeout: 60, step: 3"] {
        fs::write(&file, source.replace("base: 2, timeout: 60", bad)).unwrap();
        let report = json_output(&app, &["check", "--locked", "--json"], 1);
        assert_eq!(report["diagnostics"][0]["code"], "E0307", "{report}");
    }
}
