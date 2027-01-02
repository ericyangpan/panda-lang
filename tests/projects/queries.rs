use super::*;

fn field<'a>(rows: &'a Value, key: &str) -> Vec<&'a str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| r[key].as_str().unwrap())
        .collect()
}

fn snapshot(temp: &Temp, app: &Path) {
    let old = temp.0.join("old");
    fs::create_dir(&old).unwrap();
    fs::create_dir(old.join("src")).unwrap();
    for file in ["Panda.lock", "Panda.toml"] {
        fs::copy(app.join(file), old.join(file)).unwrap();
    }
    copy_sources(&app.join("src"), &old.join("src"));
    panda(&old, &["check", "--locked"], 0);
}

fn change(app: &Path, effects_only: bool) -> Value {
    let mut args = vec!["diff", "../old", "--json"];
    if effects_only {
        args.push("--effects");
    }
    json_output(app, &args, 0)
}

#[test]
fn inspect_distinguishes_propagated_failure_from_a_returned_err() {
    let source = r#"fn decline()
  fails Bounds

  fail Bounds

fn propagate(mut n: Int)
  fails Bounds
  uses Console

  n = 7
  do print("visible")
  try decline()

fn return_error(mut n: Int) -> Result[Int, Bounds]
  n = 7
  Err(Bounds)

type Counter
  mut n: Int

extend Counter
  fn propagate!()
    fails Bounds

    @n = 8
    fail Bounds

  fn return_error!() -> Result[Int, Bounds]
    @n = 8
    Err(Bounds)

fn main()
  uses Console

  mut n = 3
  do print((do propagate(mut n)).err?())
  do print(n)
  do print(return_error(mut n).err?())
  do print(n)
  mut c = Counter(n: 4)
  do print(c.propagate!().err?())
  do print(c.n)
  do print(c.return_error!().err?())
  do print(c.n)
"#;
    let (_temp, project) = program(&[("main", source)]);
    let app = project.directory();
    // All four calls answer err?() identically. Only normal returns commit.
    assert_eq!(
        panda(app, &["run"], 0).stdout,
        b"visible\ntrue\n3\ntrue\n7\ntrue\n4\ntrue\n8\n"
    );
    let inspect = |name| json_output(app, &["inspect", name, "--json"], 0);
    let mut failure = json!({
        "parameters": [{"index": 0, "protection": "writeBackOnReturn"}],
        "normalReturn": "commit", "escapingFailure": "preserve"
    });
    let receiver = inspect("Counter.propagate!");
    assert_eq!(receiver["symbol"]["contract"]["parameters"][0]["name"], "@");
    assert_eq!(receiver["mutation"], failure);
    failure["externalEffects"] = json!("notRolledBack");
    assert_eq!(inspect("propagate")["mutation"], failure);
    for name in ["return_error", "Counter.return_error!"] {
        assert_eq!(
            inspect(name)["mutation"],
            json!({
                "parameters": [{"index": 0, "protection": "writeBackOnReturn"}],
                "normalReturn": "commit", "returnedErr": "commit"
            })
        );
    }
    let text = |name| String::from_utf8(panda(app, &["inspect", name], 0).stdout).unwrap();
    let escaped = text("propagate");
    assert!(escaped.contains("Escaping failure preserves mutable inputs"));
    assert!(escaped.contains("External effects  never rolled back"));
    assert!(!escaped.contains("returned Err"));
    let returned = text("Counter.return_error!");
    assert!(returned.contains("normal return commits changes, including a returned Err"));
    assert!(!returned.contains("Escaping failure"));
    assert!(inspect("decline").get("mutation").is_none());
}

#[test]
fn capability_find_shows_source_imports_labels_and_receiver_types() {
    let temp = Temp::new();
    let find = |name| {
        let output = panda(&temp.0, &["capabilities", "--find", name], 0);
        assert!(output.stderr.is_empty());
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(
        find("PARSE_Decimal"),
        "use std.text  |  try text.parse_decimal(text: String) -> Decimal fails text.TextError forbids HeapAlloc\n"
    );
    assert_eq!(
        find("join"),
        concat!(
            "use std.path  |  try path.join(base: String, part: String) -> String fails path.PathError\n",
            "use std.text  |  try text.join(items: Array[String], *, with: String) -> String fails text.TextError\n"
        )
    );
    assert_eq!(
        find("decode"),
        "use std.json  |  try json.decode[T: Decodable](text: String) -> T fails json.DecodeError\n"
    );
    assert_eq!(
        find("merge_sorted"),
        "use std.collections  |  collections.merge_sorted[T: Ordered](left: Array[T], right: Array[T]) -> Array[T]  [both inputs sorted by T.before?]\n"
    );
    assert_eq!(
        find("read"),
        "use std.fs  |  try do fs.read(path: String) -> String fails fs.FileError uses FileSystem.Read\n"
    );
    assert_eq!(
        find("read_bytes"),
        "use std.fs  |  try do fs.read_bytes(path: String) -> Buffer[Byte] fails fs.FileError uses FileSystem.Read\n"
    );
    assert!(find("print").starts_with("do print[T](value: T) -> Unit uses Console"));
    assert!(find("SORTED?").contains("collections.sorted?["));
    assert!(!find("sorted").contains("sorted?"));
    let writes = find("set!");
    assert!(writes.contains("mut value: Buffer[Byte]  |  try value.set!"));
    assert!(writes.contains("mut value: Map[K, V]  |  value.set!"));
    let errors = find("path");
    for ty in ["DecodeError", "EncodeError"] {
        assert!(errors.contains(&format!(
            "use std.json  |  value: json.{ty}  |  value.path() -> String"
        )));
    }
}

#[test]
fn capability_find_requires_a_single_complete_short_name() {
    let temp = Temp::new();
    for name in ["parse_", "joins", "std.text.join", "Int", "join*", "JOIN!"] {
        let query = json_output(&temp.0, &["capabilities", "--json", "--find", name], 0);
        assert_eq!(query["mode"], "find");
        assert_eq!(query["filter"], name);
        assert_eq!(query["symbols"], json!([]));
    }
    let missing = panda(&temp.0, &["capabilities", "--find", "joins"], 0);
    assert_eq!(missing.stdout, b"No matching functions or methods.\n");
    let ordinary = json_output(&temp.0, &["capabilities", "join", "--json"], 0);
    assert_eq!(ordinary["symbols"], json!([]));
    assert!(ordinary.get("mode").is_none());
    for args in [
        &["capabilities", "--find"][..],
        &["capabilities", "--find", ""],
        &["capabilities", "--find", "--json"],
        &["capabilities", "--find", "join", "--find", "read"],
        &["capabilities", "std.text", "--find", "join"],
        &["capabilities", "--find", "join", "std.path"],
    ] {
        let failure = panda(&temp.0, args, 2);
        assert!(failure.stdout.is_empty());
        assert!(
            String::from_utf8(failure.stderr)
                .unwrap()
                .contains("--find")
        );
    }
}

#[test]
fn inspect_distinguishes_builtin_contracts_from_missing_declarations() {
    let tmp = Temp::new();
    let app = tmp.package("example", false);
    fs::write(
        app.join("src/main.panda"),
        "use std.math\nuse std.text\nfn trim() -> Int => math.min(2, 3)\nfn main()\n  discard trim()\n  discard text.trim(\" a \")",
    )
    .unwrap();
    let result = json_output(&app, &["inspect", "trim", "--json"], 0);
    assert_eq!(result["symbol"]["name"], "example.trim");
    for argument in [
        "std.fs.read_bytes",
        "std.math.min",
        "'std.path.absolute?'",
        "std.path.normalize",
        "std.path.stem",
        "std.path.with_extension",
        "std.path.with_name",
        "std.path.with_stem",
        "std.text.trim",
        "'std.text.blank?'",
        "'Result.ok?'",
        "'Array.rotate!'",
        "Map.keys",
        "std.text.TextError",
    ] {
        let name = argument.trim_matches('\'');
        let answer = json_output(&app, &["inspect", name, "--json"], 1);
        let message = answer["diagnostics"][0]["message"].as_str().unwrap();
        assert!(
            message.contains(&format!("panda capabilities {argument}")),
            "{message}"
        );
        let catalog = json_output(&app, &["capabilities", name, "--json"], 0);
        assert_eq!(catalog["symbols"][0]["name"], name);
    }
    for name in ["std.text.trimmed", "std.math.mi", "std.text"] {
        let answer = json_output(&app, &["inspect", name, "--json"], 1);
        assert_eq!(
            answer["diagnostics"][0]["message"],
            format!("unknown symbol '{name}'")
        );
    }
}

#[test]
fn inspect_keeps_sdk_helpers_out_of_names_and_reference_paths() {
    let tmp = Temp::new();
    let app = tmp.package("example", false);
    fs::write(
        module_path(&app, "lookup"),
        r#"use std.collections
  Ordered
  lower_bound
  duplicates

pub fn insertion_index(rows: Array[Int]) -> Int
  lower_bound(rows, 2)

pub fn selected_keys(rows: Array[Int]) -> Array[Int]
  duplicates(rows)

pub fn earlier?[T: Ordered](left: T, right: T)
  T.before?(left, right)
"#,
    )
    .unwrap();
    fs::write(
        app.join("src/main.panda"),
        r#"use lookup
fn main()
  discard lookup.insertion_index([1, 2])
  discard lookup.selected_keys([1, 1])
  discard lookup.earlier?(1, 2)
"#,
    )
    .unwrap();
    json_output(&app, &["lint", "--json"], 0);
    for name in ["insertion_index", "selected_keys"] {
        let report = json_output(&app, &["inspect", name, "--json"], 0);
        assert_eq!(report["symbol"]["name"], format!("example.lookup.{name}"));
        for prefix in ["$std.collections.", "collections."] {
            let id = format!("{prefix}{name}");
            let unknown = json_output(&app, &["inspect", &id, "--json"], 1);
            assert_eq!(
                unknown["diagnostics"][0]["message"],
                format!("unknown symbol '{id}'")
            );
        }
    }

    let query = |name, view| json_output(&app, &["inspect", name, view, "--json"], 0);
    let order = query("std.collections.Ordered", "--refs");
    assert_eq!(
        field(&order["references"], "from"),
        ["example.lookup", "example.lookup.earlier?"]
    );
    for (name, caller) in [
        (
            "std.collections.lower_bound",
            "example.lookup.insertion_index",
        ),
        ("std.collections.duplicates", "example.lookup.selected_keys"),
        ("std.collections.Ordered.before?", "example.lookup.earlier?"),
    ] {
        let callers = query(name, "--callers");
        assert_eq!(field(&callers["references"], "from"), [caller], "{callers}");
        let impact = query(name, "--impact");
        assert_eq!(
            field(&impact["affected"], "from"),
            [caller, "example.main"],
            "{impact}"
        );
        assert_eq!(impact["affected"][1]["depth"], 2);
    }
}

#[test]
fn inspect_locates_collection_members_at_their_respective_imports() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    for (file, text) in [
        (
            "a",
            "use std.collections.duplicates\nfn copies() -> Array[Int] => duplicates([1, 1])\n",
        ),
        (
            "b",
            "use std.collections\n  Ordered\nfn earlier?[T: Ordered](a: T, b: T) => T.before?(a, b)\n",
        ),
        (
            "c",
            "use std.collections\n  lower_bound\nfn rank() -> Int => lower_bound([1, 2], 2)\n",
        ),
        (
            "d",
            "use std.collections\nfn counts() -> Map[Int, Int] => collections.frequencies([1])\n",
        ),
    ] {
        fs::write(app.join(format!("src/{file}.panda")), text).unwrap();
    }
    fs::write(app.join("src/main.panda"), "fn main()\n  ()\n").unwrap();
    for (member, file) in [
        ("duplicates", "a"),
        ("Ordered", "b"),
        ("Ordered.before?", "b"),
        ("lower_bound", "c"),
        ("frequencies", "d"),
    ] {
        let name = format!("std.collections.{member}");
        let report = json_output(&app, &["inspect", &name, "--json"], 0);
        let location = &report["symbol"]["location"];
        assert_eq!(
            Path::new(location["file"].as_str().unwrap())
                .file_stem()
                .unwrap(),
            file
        );
        assert_eq!(location["startByte"], 8);
        assert_eq!(location["endByte"], 19);
        if member == "frequencies" {
            let memory = json_output(&app, &["inspect", &name, "--memory", "--json"], 0);
            let sites = memory["memory"]["sites"].as_array().unwrap();
            assert!(!sites.is_empty());
            assert!(sites.iter().all(|site| site["location"] == *location));
        }
    }
}

#[test]
fn inspect_reports_importable_sdk_declarations_as_public_without_exporting_them() {
    let tmp = Temp::new();
    let app = tmp.package("example", false);
    fs::write(
        app.join("src/main.panda"),
        r#"## Import the comparison functions.
use std.collections

## Find the first insertion point.
pub fn find(rows: Array[Int]) -> Int
  collections.lower_bound(rows, 1)

fn main()
  discard find([1])
"#,
    )
    .unwrap();
    for name in ["std.collections.lower_bound", "std.collections.Ordered"] {
        let report = json_output(&app, &["inspect", name, "--json"], 0);
        assert_eq!(report["symbol"]["public"], true);
        assert_eq!(report["symbol"]["visibility"], "pub");
        assert!(report["symbol"].get("documentation").is_none());
        let text = panda(&app, &["inspect", name], 0);
        assert!(text.stdout.starts_with(b"pub "));
    }
    let docs = json_output(&app, &["doc", "--json"], 0);
    let names = field(&docs["symbols"], "name");
    assert!(names.contains(&"example.find"));
    assert!(names.iter().all(|name| !name.starts_with("std.")));
    let find = json_output(&app, &["inspect", "find", "--json"], 0);
    assert_eq!(
        find["symbol"]["documentation"],
        "Find the first insertion point."
    );
}

#[test]
fn interface_aliases_retain_source_references_and_report_canonical_bounds() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "labels"),
        "pub interface Label\n  fn label() -> String\n\npub alias Face = Label\n",
    )
    .unwrap();
    let main = app.join("src/main.panda");
    let source = r#"use labels.Face

pub type Book
  pub name: String

extend Book as Face
  fn label() -> String => @name

pub fn show[T: Face](item: T) -> String => item.label()

fn main()
  uses Console

  let book = Book(name: "Panda")
  do print(show(book))
  do print((book as Face).label())
"#;
    fs::write(&main, source).unwrap();
    assert_eq!(
        panda(&app, &["run", "--locked"], 0).stdout,
        b"Panda\nPanda\n"
    );
    json_output(&app, &["verify", "--json"], 0);
    let refs = json_output(&app, &["inspect", "--refs", "Face", "--json"], 0);
    assert_eq!(
        field(&refs["references"], "kind"),
        ["import", "type", "type", "type"]
    );
    let contract =
        |id| json_output(&app, &["inspect", id, "--json"], 0)["symbol"]["contract"].clone();
    assert_eq!(
        contract("show")["bounds"],
        json!({"T": "demo.labels.Label"})
    );
    assert_eq!(
        contract("demo.Book as demo.labels.Label")["interface"],
        "demo.labels.Label"
    );
    snapshot(&temp, &app);
    fs::write(&main, source.replace("Face", "Label")).unwrap();
    assert_eq!(change(&app, false)["changes"], json!([]));
}

#[test]
fn private_error_groups_compare_expanded_public_failures() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let math = module_path(&app, "math");
    let source = "errors Local = Overflow\n\npub fn run()\n  fails Local\n\n  ()\n";
    fs::write(&math, source).unwrap();
    fs::write(app.join("src/main.panda"), "fn main() => ()\n").unwrap();
    snapshot(&temp, &app);
    fs::write(&math, source.replace("Local", "Renamed")).unwrap();
    let diff = change(&app, false);
    assert_eq!(diff["checked"], true, "{diff}");
    assert_eq!(diff["changes"], json!([]));
    fs::write(&math, source.replace("Overflow", "Overflow, Bounds")).unwrap();
    let diff = change(&app, false);
    assert_eq!(diff["checked"], true, "{diff}");
    assert_eq!(field(&diff["changes"], "name"), ["demo.math.run"]);
    assert_eq!(
        diff["changes"][0]["after"]["fails"],
        json!(["Bounds", "Overflow"]),
        "{diff}"
    );
}

#[test]
fn one_alias_change_reaches_an_unchanged_function_and_all_callers() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let aliases = module_path(&app, "permissions");
    fs::write(&aliases, "pub effects Log = Console").unwrap();
    fs::write(module_path(&app, "report"),"use permissions.Log\neffects Write = Log\npub fn show(n: Int)\n  uses Write\n  do print(n)").unwrap();
    fs::write(
        app.join("src/main.panda"),
        "use report.show\nfn caller()\n  uses Console\n  do show(42)\nfn main()\n  uses Console\n\n  do caller()",
    )
    .unwrap();
    snapshot(&temp, &app);
    let id = "demo.permissions.Log";
    let refs = json_output(&app, &["inspect", "--refs", id, "--json"], 0);
    assert_eq!(field(&refs["references"], "kind"), ["import", "effect"]);
    assert_eq!(change(&app, false)["changes"], json!([]));
    // Set membership, not spelling or source positions, determines equality.
    fs::write(&aliases, "\n\npub effects Log = Console, Console").unwrap();
    assert_eq!(change(&app, true)["changes"], json!([]));
    fs::write(&aliases, "pub effects Log = Network, Console").unwrap();
    let err = json_output(&app, &["check", "--json"], 1);
    assert_eq!(err["diagnostics"][0]["missingEffects"], json!(["Network"]));
    let impact = json_output(&app, &["inspect", "--impact", "Log", "--json"], 0);
    assert_eq!(impact["checked"], false);
    assert_eq!(impact["diagnostics"], err["diagnostics"]);
    assert_eq!(
        field(&impact["affected"], "from"),
        [
            "demo.report.Write",
            "demo.report.show",
            "demo.caller",
            "demo.main"
        ]
    );
    assert_eq!(impact["affected"][3]["depth"], 4);
    let diff = change(&app, true);
    assert_eq!(diff["checked"], false);
    assert_eq!(field(&diff["changes"], "name"), [id, "demo.report.show"]);
    assert_eq!(diff["changes"][1]["addedEffects"], json!(["Network"]));
    assert_eq!(
        diff["changes"][1]["affected"],
        json!(["demo.caller", "demo.main"])
    );
    assert_eq!(
        diff["changes"][0]["beforeSites"].as_array().unwrap().len(),
        4
    );
    assert_eq!(
        diff["changes"][0]["afterSites"].as_array().unwrap().len(),
        4
    );
    let show = json_output(&app, &["inspect", "show", "--json"], 0);
    assert_eq!(
        show["symbol"]["contract"]["effects"],
        json!(["Console", "Network"])
    );
    panda(&app, &["fix"], 1);
    assert_eq!(
        fs::read_to_string(aliases).unwrap(),
        "pub effects Log = Network, Console"
    );
}

#[test]
fn public_signature_changes_survive_incompatible_callers_and_visibility_changes() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    snapshot(&temp, &app);
    let math = app.join("src/math/square.panda");
    let original = fs::read_to_string(&math).unwrap();
    for (decl, kind) in [
        (
            "pub fn square(mut n: Int) -> Int\n  fails Overflow\n  try (n * n)",
            "changed",
        ),
        ("pub fn square(n: Int) -> Bool\n  n == 0", "changed"),
        ("pub fn square(n: Int) -> Int\n  n", "changed"),
        ("fn square(n: Int) -> Int\n  n", "removed"),
        ("fn helper() -> Int\n  0", "removed"),
    ] {
        fs::write(&math, decl).unwrap();
        let diff = change(&app, false);
        assert_eq!(diff["checked"], false, "{diff}");
        assert_eq!(diff["changes"][0]["kind"], kind);
        assert_eq!(diff["changes"][0]["before"]["fails"], json!(["Overflow"]));
        assert_eq!(
            diff["changes"][0]["affected"],
            json!([
                "demo.main",
                "demo.math.test_overflow",
                "demo.math.test_square"
            ])
        );
        assert_eq!(change(&app, true)["changes"], json!([]));
        if decl.contains("mut n") {
            assert_eq!(
                diff["changes"][0]["after"]["parameters"][0]["access"],
                "mut"
            );
            let direct = json_output(&app, &["inspect", "--callers", "math.square", "--json"], 0);
            assert_eq!(
                field(&direct["references"], "from"),
                [
                    "demo.main",
                    "demo.math.test_square",
                    "demo.math.test_overflow"
                ]
            );
        }
    }
    fs::write(&math, original.replace("n * n", "n + n")).unwrap();
    let diff = change(&app, false);
    assert_eq!(diff["checked"], true);
    assert_eq!(diff["changes"], json!([]));
}

#[test]
fn imports_are_distinct_from_calls_and_recursion_terminates() {
    let (_temp, p) = program(&[
        (
            "left",
            "pub fn walk(x: Int) -> Int\n  if x == 0\n    4\n  else\n    again()\nfn again() -> Int\n  walk(0)",
        ),
        ("right", "pub fn walk() -> Int\n  42"),
        (
            "main",
            "use left.walk\nfn main()\n  uses Console\n\n  do print(walk(0))\n  do print(walk(1))",
        ),
    ]);
    let app = p.directory();
    let e = json_output(app, &["inspect", "walk", "--json"], 1);
    assert!(
        e["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("ambiguous")
    );
    let refs = json_output(app, &["inspect", "--refs", "left.walk", "--json"], 0);
    assert_eq!(
        field(&refs["references"], "kind"),
        ["call", "import", "call", "call"]
    );
    let calls = json_output(
        app,
        &["inspect", "--callers", "demo.left.walk", "--json"],
        0,
    );
    assert_eq!(
        field(&calls["references"], "from"),
        ["demo.left.again", "demo.main", "demo.main"]
    );
    let impact = json_output(app, &["inspect", "--impact", "left.walk", "--json"], 0);
    assert_eq!(
        field(&impact["affected"], "from"),
        ["demo.left.again", "demo.main"]
    );
    let other = json_output(app, &["inspect", "--callers", "right.walk", "--json"], 0);
    assert_eq!(other["references"], json!([]));
    let external = json_output(
        app.parent().unwrap(),
        &["inspect", "right.walk", "--project", "demo", "--json"],
        0,
    );
    assert_eq!(external["symbol"]["name"], "demo.right.walk");
}

#[test]
fn docs_include_checked_public_types_methods_and_expanded_effects_only() {
    let (_temp, p) = program(&[
        (
            "data",
            "pub type Item\n  pub init\n  pub n: Int\nextend Item\n  pub fn number() -> Int\n    @n\n  fn secret() -> Int\n    5\npub type Problem\n  Wrong\n  Empty\neffects Report = Console\npub fn emit(n: Int)\n  uses Report\n  do print(n)",
        ),
        (
            "main",
            "use data.Item\nuse data.emit\nfn main()\n  uses Console\n\n  do emit(n: Item(n: 1).number())",
        ),
    ]);
    let app = p.directory();
    let docs = String::from_utf8(panda(app, &["doc"], 0).stdout).unwrap();
    assert!(docs.contains("demo.data.emit(n: Int) -> Unit uses Console"));
    assert!(docs.contains("demo.data.Item.number(@: demo.data.Item)"));
    assert!(docs.contains("demo.data.Problem = Wrong | Empty"));
    for s in ["secret", "test_square", "Report"] {
        assert!(!docs.contains(s));
    }
    panda(app, &["doc", "-o", "API.md", "--locked"], 0);
    assert_eq!(fs::read_to_string(app.join("API.md")).unwrap(), docs);
    panda(app, &["doc", "-o", "src/main.panda"], 1);
    let json = json_output(app, &["doc", "--json"], 0);
    assert_eq!(json["symbols"].as_array().unwrap().len(), 5);
    let method = json_output(app, &["inspect", "--callers", "Item.number", "--json"], 0);
    assert_eq!(field(&method["references"], "from"), ["demo.main"]);
    let calls = json_output(app, &["inspect", "--callers", "Item", "--json"], 0);
    assert_eq!(field(&calls["references"], "kind"), ["constructor"]);
    let refs = json_output(app, &["inspect", "--refs", "Item", "--json"], 0);
    assert!(field(&refs["references"], "kind").contains(&"type"));
}

#[test]
fn static_storage_sites_are_distinct_from_measured_costs() {
    let (_temp, p) = program(&[(
        "main",
        "fn work() -> Int\n  mut a = Array(2, 7)\n  let old = a\n  a.fill!(4)\n  mut b = Buffer(2, 1)\n  b.fill!(0)\n  let v = b.view()\n  let n = v.length()\n  let snapshot = Array(take b)\n  old.length()\nfn main()\n  uses Console\n\n  do print(work())",
    )]);
    let app = p.directory();
    let inspect = json_output(app, &["inspect", "work", "--memory", "--json"], 0);
    let memory = &inspect["memory"];
    assert_eq!(memory["measured"], false);
    assert_eq!(memory["runtimeAllocations"], Value::Null);
    assert_eq!(memory["copiedBytes"], Value::Null);
    for (kind, count) in [
        ("allocate", 2),
        ("possibleAllocation", 1),
        ("view", 1),
        ("exclusiveWrite", 1),
        ("reuse", 1),
    ] {
        assert_eq!(memory["counts"][kind], count, "{memory}");
    }
    assert!(memory["counts"]["move"].as_u64().unwrap() > 0);
    assert!(memory["counts"]["retain"].as_u64().unwrap() > 0);
    let profile = panda(app, &["run", "--profile", "memory"], 0);
    assert_eq!(profile.stdout, b"2\n");
    let measured: Value = serde_json::from_slice(&profile.stderr).unwrap();
    assert_eq!(measured["memory"]["copiedBytes"], 0);
    assert_eq!(measured["memory"]["allocations"], 3);
    let source = app.join("src/main.panda");
    let sparse = fs::read_to_string(&source).unwrap().replace(
        "a.fill!(4)",
        "match a.set!(0, 4)\n    Ok(_) -> ()\n    Err(_) -> ()",
    );
    fs::write(&source, sparse).unwrap();
    let inspect = json_output(app, &["inspect", "work", "--memory", "--json"], 0);
    assert_eq!(inspect["memory"]["counts"]["possibleCopy"], 1);
    assert!(
        inspect["memory"]["counts"]
            .get("possibleAllocation")
            .is_none()
    );
    let profile = panda(app, &["run", "--profile", "memory"], 0);
    let measured: Value = serde_json::from_slice(&profile.stderr).unwrap();
    assert_eq!(measured["memory"]["copiedBytes"], 16);
}

#[test]
fn array_shortening_reports_the_two_public_storage_sites() {
    let source = r#"fn main()
  fails Bounds
  uses Console

  mut rows = Array(4096, 7)
  let original = rows
  try rows.truncate!(3)
  let prefix = rows
  rows.clear!()
  do print(original.length())
  do print(prefix.length())
  do print(rows.length())
"#;
    let (_temp, p) = program(&[("main", source)]);
    let app = p.directory();
    let report = json_output(app, &["inspect", "main", "--memory", "--json"], 0);
    let counts = &report["memory"]["counts"];
    assert_eq!(counts["possibleCopy"], 1);
    assert_eq!(counts["possibleAllocation"], 1);
    let run = panda(app, &["run", "--profile", "memory"], 0);
    assert_eq!(run.stdout, b"4096\n3\n0\n");
    let profile: Value = serde_json::from_slice(&run.stderr).unwrap();
    let sites = profile["sites"].as_array().unwrap();
    for (method, bytes) in [("truncate!", 24), ("clear!", 0)] {
        let site = sites.iter().find(|s| s["operation"] == method).unwrap();
        assert_eq!(site["copiedBytes"], bytes);
        assert_eq!(site["allocations"], 1);
        assert_eq!(site["heapBytes"], bytes + 16);
        assert_eq!(
            site["location"]["startByte"],
            source.find(&format!("rows.{method}")).unwrap()
        );
    }
}

#[test]
fn broken_method_calls_keep_their_resolved_receiver_in_independent_bodies() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let data = module_path(&app, "data");
    let original =
        "pub type Item\n  pub init\n  pub n: Int\nextend Item\n  pub fn value() -> Int\n    @n";
    fs::write(&data, original).unwrap();
    fs::write(app.join("src/main.panda"),"use data.Item\nfn first(i: Item) -> Int\n  i.value()\nfn second() -> Int\n  Item(n: 2).value()\nfn main()\n  uses Console\n\n  do print(Item(n: 1).value())").unwrap();
    snapshot(&temp, &app);
    fs::write(&data, original.replace("value()", "value(x: Int)")).unwrap();
    let calls = json_output(&app, &["inspect", "--callers", "Item.value", "--json"], 0);
    assert_eq!(calls["checked"], false);
    assert_eq!(calls["diagnostics"][0]["code"], "E0302");
    assert_eq!(
        field(&calls["references"], "from"),
        ["demo.first", "demo.second", "demo.main"]
    );
    let diff = change(&app, false);
    assert_eq!(
        diff["changes"][0]["afterSites"].as_array().unwrap().len(),
        3
    );
    panda(&app, &["build"], 1);
}

#[test]
fn removing_an_effect_alias_preserves_the_old_impact_and_marks_unknown_sets() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let log = module_path(&app, "log");
    fs::write(&log, "pub effects Log = Console").unwrap();
    fs::write(
        app.join("src/main.panda"),
        "use log.Log\npub fn show()\n  uses Log\n  do print(1)\nfn main()\n  uses Console\n\n  do show()",
    )
    .unwrap();
    snapshot(&temp, &app);
    fs::write(&log, "# no exports").unwrap();
    let diff = change(&app, true);
    assert_eq!(diff["checked"], false);
    assert_eq!(diff["changes"][0]["name"], "demo.log.Log");
    assert_eq!(diff["changes"][0]["kind"], "removed");
    assert_eq!(
        diff["changes"][0]["affected"],
        json!(["demo.main", "demo.show"])
    );
    assert_eq!(diff["changes"][1]["name"], "demo.show");
    assert_eq!(diff["changes"][1]["after"]["effects"], Value::Null);
    assert_eq!(diff["changes"][1]["removedEffects"], Value::Null);
    assert_eq!(diff["changes"][1]["addedEffects"], Value::Null);
    panda(&app, &["doc"], 1);
    panda(&app, &["build"], 1);
}

#[test]
fn lint_reports_unused_capabilities_without_narrowing_callers_or_editing_contracts() {
    let api = "pub effects Wide = Console, Network\npub fn log()\n  uses Wide\n  do print(9)\n";
    let caller =
        "use api.log\nuse api.Wide\nuse math.square\nfn relay()\n  uses Wide\n  do log()\n";
    let (_temp, p) = program(&[("api", api), ("main", caller)]);
    let app = p.directory();
    let inspect = json_output(app, &["inspect", "log", "--json"], 0);
    assert_eq!(
        inspect["symbol"]["contract"]["effects"],
        json!(["Console", "Network"])
    );
    assert_eq!(inspect["bodyRequirements"]["effects"], json!(["Console"]));
    assert_eq!(inspect["bodyRequirements"]["calls"][0]["name"], "print");
    let relay = json_output(app, &["inspect", "relay", "--json"], 0);
    assert_eq!(
        relay["bodyRequirements"]["effects"],
        json!(["Console", "Network"])
    );
    assert_eq!(
        relay["bodyRequirements"]["calls"][0]["name"],
        "demo.api.log"
    );
    let report = json_output(app, &["lint", "--locked", "--json"], 1);
    assert_eq!(field(&report["diagnostics"], "code"), ["E0904", "E0903"]);
    assert_eq!(
        report["diagnostics"][0]["unusedEffects"],
        json!(["Network"])
    );
    assert_eq!(report["ok"], false);
    assert_eq!(
        field(&report["diagnostics"], "severity"),
        ["error", "error"]
    );
    panda(app, &["check", "--locked"], 0);
    panda(app, &["fix"], 0);
    assert_eq!(fs::read_to_string(module_path(app, "api")).unwrap(), api);
    assert_eq!(
        fs::read_to_string(app.join("src/main.panda")).unwrap(),
        caller.replace("use math.square\n", "")
    );
    fs::write(
        app.join("src/main.panda"),
        caller.replace("uses Wide", "uses Console"),
    )
    .unwrap();
    let error = json_output(app, &["check", "--json"], 1);
    assert_eq!(error["diagnostics"][0]["code"], "E0501");
    let lint = json_output(app, &["lint", "--json"], 1);
    assert_eq!(lint["status"], "blocked");
    assert_eq!(lint["prerequisite"], "check");
    assert_eq!(lint["ok"], false);
    assert_eq!(lint["diagnostics"], json!([]));
}

#[test]
fn lint_distinguishes_member_imports_from_namespace_calls_in_scripts() {
    let temp = Temp::new();
    let path = temp.0.join("script.panda");
    let imports =
        "use std.collections\nuse std.collections\n  Ordered\n  lower_bound\n  duplicates\n\n";
    let body = r#"fn index[T: collections.Ordered](values: Array[T], item: T) -> Int
  collections.lower_bound(values, item)

fn main()
  discard index([1], 1)
  discard collections.duplicates([1])
  discard duplicates([1])
"#;
    let source = format!("{imports}{body}");
    fs::write(&path, &source).unwrap();
    let lint = json_output(&temp.0, &["lint", "script.panda", "--json"], 1);
    assert_eq!(
        field(&lint["diagnostics"], "message"),
        [
            "unused import 'std.collections.Ordered'",
            "unused import 'std.collections.lower_bound'",
        ]
    );
    let preview = json_output(&temp.0, &["fix", "script.panda", "--dry-run", "--json"], 0);
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    let applied = json_output(&temp.0, &["fix", "script.panda", "--json"], 0);
    assert_eq!(preview["edits"], applied["edits"]);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!("use std.collections\nuse std.collections\n  duplicates\n\n{body}")
    );
    panda(&temp.0, &["lint", "script.panda"], 0);
}

#[test]
fn lint_distinguishes_member_imports_from_qualified_project_references() {
    let api = r#"pub effects Output = Console
pub const limit = 42
pub type State
  Ready
  Waiting
pub type Item
  pub init
  pub value: Int
pub fn read(item: Item) -> Int => item.value
"#;
    let imports = "use api\nuse api\n  Output\n  limit\n  State\n  Item\n  read\n\n";
    let body = r#"fn main()
  uses api.Output

  let item: api.Item = api.Item(value: api.limit)
  let state: api.State = Ready
  match state
    Ready -> do print(api.read(item))
    Waiting -> ()
"#;
    let source = format!("{imports}{body}");
    let (_temp, project) = program(&[("api", api), ("main", &source)]);
    let app = project.directory();
    let refs = |id| {
        let report = json_output(app, &["inspect", id, "--refs", "--json"], 0);
        report["references"].clone()
    };
    assert_eq!(field(&refs("api.read"), "kind"), ["import", "call"]);
    let lint = json_output(app, &["lint", "--json"], 1);
    assert_eq!(
        field(&lint["diagnostics"], "message"),
        [
            "unused import 'demo.api.Output'",
            "unused import 'demo.api.limit'",
            "unused import 'demo.api.Item'",
            "unused import 'demo.api.read'",
        ]
    );
    panda(app, &["fix"], 0);
    assert_eq!(
        fs::read_to_string(app.join("src/main.panda")).unwrap(),
        format!("use api\nuse api\n  State\n\n{body}")
    );
    assert_eq!(field(&refs("api.read"), "kind"), ["call"]);
    panda(app, &["lint"], 0);
    assert_eq!(panda(app, &["run"], 0).stdout, b"42\n");
}

#[test]
fn lint_counts_a_domain_import_used_only_in_an_invalid_pattern() {
    let identity = "pub type Email = String where valid?(@)\n\nfn valid?(text: String) => text.contains?(\"@\")\n";
    let source = r#"use identity
use identity.Email

fn main()
  match identity.Email("invalid")
    Ok(_) -> ()
    Err(Invalid[Email]) -> ()
"#;
    let (_temp, project) = program(&[("identity", identity), ("main", source)]);
    let app = project.directory();
    let main = app.join("src/main.panda");
    let refs = json_output(app, &["inspect", "identity.Email", "--refs", "--json"], 0);
    assert_eq!(
        field(&refs["references"], "kind"),
        ["import", "constructor", "type"]
    );
    panda(app, &["lint"], 0);
    panda(app, &["fix"], 0);
    assert_eq!(fs::read_to_string(&main).unwrap(), source);

    let qualified = source.replace("Invalid[Email]", "Invalid[identity.Email]");
    fs::write(&main, &qualified).unwrap();
    panda(app, &["fix"], 0);
    assert_eq!(
        fs::read_to_string(&main).unwrap(),
        qualified.replace("use identity.Email\n", "")
    );
    panda(app, &["lint"], 0);
}

#[test]
fn lint_respects_implicit_variant_uses_and_limits_lint_errors_to_the_root() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let dep = temp.package("lib", true);
    fs::write(
        module_path(&dep, "data"),
        "pub type State\n  Ready\n  Waiting\nfn local()\n  uses Network\n  ()",
    )
    .unwrap();
    edit_dependency(&app, "lib", Some(("../lib", "*"))).unwrap();
    fs::write(
        app.join("src/main.panda"),
        "use lib.data.State\nfn main()\n  uses Console\n\n  match Ready\n    Ready -> do print(1)\n    Waiting -> ()\n",
    )
    .unwrap();
    panda(&dep, &["lint"], 1);
    panda(&app, &["lint", "--locked"], 0);
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"1\n");
}

#[test]
fn permission_diagnostics_locate_inputs_and_provide_only_reviewable_edits() {
    let set = "pub fn set(mut n: Int)\n  n = 4";
    for arg in ["n", "(n)", "((n))"] {
        let main = format!(
            "use ops.set\nfn work() -> Int\n  mut n = 0\n  set({arg})\n  n\nfn main()\n  uses Console\n\n  do print(work())"
        );
        let (_temp, p) = program(&[("ops", set), ("main", &main)]);
        let app = p.directory();
        let issue = &json_output(app, &["check", "--json"], 1)["diagnostics"][0];
        assert_eq!(issue["code"], "E0401");
        assert_eq!(issue["requiredAccess"], "mut");
        let verification = json_output(app, &["verify", "--json"], 1);
        assert_eq!(&verification["diagnostics"][0], issue);
        assert_eq!(issue["enclosingFunction"]["name"], "demo.work");
        assert_eq!(field(&issue["reviewImpact"], "from"), ["demo.main"]);
        assert_eq!(
            issue["related"][0]["location"]["startByte"],
            set.find("n: Int").unwrap()
        );
        assert!(
            issue["related"][0]["location"]["file"]
                .as_str()
                .unwrap()
                .ends_with("ops.panda")
        );
        assert_eq!(issue["suggestions"][0]["applicability"], "review");
        let insert = &issue["suggestions"][0]["edits"][0];
        let start = insert["startByte"].as_u64().unwrap() as usize;
        assert!(main[start..].starts_with(arg));
        let file = app.join("src/main.panda");
        panda(app, &["fix"], 1);
        assert_eq!(fs::read_to_string(&file).unwrap(), main);
        let mut updated = main;
        updated.insert_str(start, insert["text"].as_str().unwrap());
        fs::write(file, updated).unwrap();
        assert_eq!(panda(app, &["run", "--locked"], 0).stdout, b"4\n");
    }
    let (_temp, p) = program(&[
        ("ops", set),
        ("main", "use ops.set\nfn main()\n  let n = 0\n  set(n)"),
    ]);
    let issue = &json_output(p.directory(), &["check", "--json"], 1)["diagnostics"][0];
    assert!(issue.get("suggestions").is_none());
    assert_eq!(
        field(&issue["related"], "message"),
        ["immutable binding declared here", "parameter declared here"]
    );
}

#[test]
fn bundled_parameter_errors_point_only_to_the_offending_arguments() {
    let source = r#"use std.math
use std.collections

fn main()
  fails Overflow

  mut items = [1, 2]
  items.append!(3)
  mut table = Map[Int, String]()
  table.set!(1, "a")
  discard try math.abs(12)
  discard collections.sorted(items)
  items.append!(true)
  discard items.replace!(0, other_value: 3)
  discard table.get(false)
  table.set!(1, 8)
  discard math.min(other_left: 1, 2)
  discard collections.unique(other_items: items)
"#;
    let (_temp, p) = program(&[("main", source)]);
    let result = json_output(p.directory(), &["check", "--json"], 1);
    let errors = result["diagnostics"].as_array().unwrap();
    let expected = [
        ("E0301", "true"),
        ("E0307", "other_value"),
        ("E0301", "false"),
        ("E0301", "8"),
        ("E0307", "other_left"),
        ("E0307", "other_items"),
    ];
    assert_eq!(errors.len(), expected.len(), "{result}");
    for (issue, (code, argument)) in errors.iter().zip(expected) {
        let primary = &issue["primary"];
        let start = primary["startByte"].as_u64().unwrap() as usize;
        let end = primary["endByte"].as_u64().unwrap() as usize;
        assert_eq!(issue["code"], code, "{issue}");
        assert_eq!(&source[start..end], argument, "{issue}");
        assert!(issue.get("related").is_none(), "{issue}");
    }
}

#[test]
fn diagnostics_keep_failure_types_and_propagation_decisions_explicit() {
    for (contract, can_propagate) in [("", false), ("  fails Overflow\n", true)] {
        let main = format!("fn compute()\n{contract}  1 + Int.max");
        let (_temp, p) = program(&[("main", &main)]);
        let issue = &json_output(p.directory(), &["check", "--json"], 1)["diagnostics"][0];
        assert_eq!(issue["code"], "E0601");
        assert_eq!(issue["failureTypes"], json!(["Overflow"]));
        assert_eq!(issue["canPropagate"], can_propagate);
        assert_eq!(
            issue["reviewOptions"],
            json!(["match", "try", "passResult"])
        );
        assert!(issue.get("suggestions").is_none());
    }
    let (_temp, p) = program(&[(
        "main",
        "fn run() -> Int\n  try (1 + 2)\nfn main()\n  uses Console\n\n  do print(run())",
    )]);
    let issue = &json_output(p.directory(), &["check", "--json"], 1)["diagnostics"][0];
    assert_eq!(issue["missingFailures"], json!(["Overflow"]));
    assert_eq!(field(&issue["reviewImpact"], "from"), ["demo.main"]);
}

#[test]
fn lint_checks_declarations_once_and_preserves_source_spans() {
    let src = "# 🐼
type bank_account
  currentBalance: Int
type state
  not_ready
effects output = Console
extend bank_account
  fn isEmpty?()
    @currentBalance == 0
  fn reset!()
    @currentBalance = 0
fn readValue(rawValue: Int) -> Int
  mut myValue = rawValue
  myValue = rawValue
  myValue
fn main()
  uses Console

  for eachItem in [1]
    match eachItem + 1
      Ok(newValue) -> do print(readValue(newValue))
      Err(myError) -> ()
";
    let temp = Temp::new();
    let file = temp.0.join("single_file.panda");
    fs::write(&file, src).unwrap();
    let report = json_output(&temp.0, &["lint", "--json", "single_file.panda"], 1);
    assert_eq!(report["ok"], false);
    let errors = &report["diagnostics"];
    assert_eq!(
        field(errors, "name"),
        [
            "bank_account",
            "currentBalance",
            "state",
            "not_ready",
            "output",
            "isEmpty?",
            "readValue",
            "rawValue",
            "myValue",
            "eachItem",
            "newValue",
            "myError",
        ]
    );
    for error in errors.as_array().unwrap() {
        let loc = &error["primary"];
        let start = loc["startByte"].as_u64().unwrap() as usize;
        let end = loc["endByte"].as_u64().unwrap() as usize;
        assert_eq!(error["name"], &src[start..end]);
        assert_eq!(error["severity"], "error");
        match error["declaration"].as_str().unwrap() {
            "type" | "variant" | "effect alias" => assert_eq!(error["code"], "E0902"),
            _ => assert_eq!(error["code"], "E0901"),
        }
    }
    let out = panda(&temp.0, &["lint", "single_file.panda"], 1);
    assert!(out.stdout.is_empty());
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("single_file.panda:2:6: error[E0902]")
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), src);
    panda(&temp.0, &["lint", "--locked", "single_file.panda"], 2);
    // An invalid initializer must not hide declarations or turn updates into bindings.
    fs::write(
        &file,
        src.replacen("myValue = rawValue", "myValue = not_here", 1),
    )
    .unwrap();
    let blocked = json_output(&temp.0, &["lint", "--json", "single_file.panda"], 1);
    assert_eq!(blocked["status"], "blocked");
    assert_eq!(blocked["diagnostics"], *errors);
}

#[test]
fn lint_accepts_uncased_names_and_method_suffixes_and_checks_standalone_effects() {
    let temp = Temp::new();
    let file = temp.0.join("script.panda");
    let src = "type 温度
  mut 当前值: Int
extend 温度
  fn below_zero?()
    @当前值 < 0
  fn reset!()
    @当前值 = 0
fn main()
  uses Console

  mut 读数 = 温度(当前值: 2)
  读数.reset!()
  if 读数.below_zero?()
    do print(-1)
";
    fs::write(&file, src).unwrap();
    panda(&temp.0, &["lint", "script.panda"], 0);
    fs::write(&file, "fn noop()\n  uses Console\n  ()\n").unwrap();
    let report = json_output(&temp.0, &["lint", "script.panda", "--json"], 1);
    assert_eq!(field(&report["diagnostics"], "code"), ["E0904"]);
    fs::write(&file, "fn main()\n  let badName = unknown").unwrap();
    let report = json_output(&temp.0, &["lint", "script.panda", "--json"], 1);
    assert_eq!(report["status"], "blocked");
    assert_eq!(field(&report["diagnostics"], "code"), ["E0901", "E0905"]);
    assert_eq!(report["diagnostics"][0]["name"], "badName");
    let check = json_output(&temp.0, &["check", "script.panda", "--json"], 1);
    assert_eq!(field(&check["diagnostics"], "code"), ["E0201"]);
}

#[test]
fn lint_checks_root_package_and_module_names_without_linting_dependencies() {
    let temp = Temp::new();
    let app = temp.package("DemoApp", false);
    rename_package(&app, "DemoApp");
    let dep = temp.package("DepLib", true);
    rename_package(&dep, "DepLib");
    fs::write(dep.join("src/Other.panda"), "pub fn badName()\n  ()").unwrap();
    edit_dependency(&app, "DepLib", Some(("../DepLib", "*"))).unwrap();
    fs::write(
        module_path(&app, "myTools"),
        "pub fn getValue() -> Int\n  1\n",
    )
    .unwrap();
    fs::write(
        app.join("src/main.panda"),
        "use myTools.getValue\nfn main()\n  uses Console\n\n  do print(getValue())\n",
    )
    .unwrap();
    let report = json_output(&app, &["lint", "--json", "--locked"], 1);
    let errors = &report["diagnostics"];
    assert_eq!(field(errors, "name"), ["DemoApp", "myTools", "getValue"]);
    assert_eq!(
        field(errors, "declaration"),
        ["package", "module", "function"]
    );
    assert!(
        errors[0]["primary"]["file"]
            .as_str()
            .unwrap()
            .ends_with("Panda.toml")
    );
    assert!(
        errors[1]["primary"]["file"]
            .as_str()
            .unwrap()
            .ends_with("myTools")
    );
    panda(&app, &["check", "--locked"], 0);
}

#[test]
fn lint_has_one_mode_and_is_silent_on_success() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let out = panda(&app, &["lint"], 0);
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
    assert_eq!(
        json_output(&app, &["lint", "--json"], 0),
        json!({"version":1,"ok":true,"diagnostics":[]})
    );
    panda(&app, &["lint", "--deny-warnings"], 2);
    let help = panda(&app, &["help"], 0);
    assert!(
        !String::from_utf8(help.stdout)
            .unwrap()
            .contains("--deny-warnings")
    );
}

#[test]
fn constant_contracts_compare_values_and_track_references() {
    let (temp, project) = program(&[
        ("limits", "const base = 21\npub const limit = base * 2\n"),
        (
            "main",
            "use limits.limit\nfn main()\n  uses Console\n  do print(limit)\n",
        ),
    ]);
    let app = project.directory();
    let inspect = json_output(app, &["inspect", "limit", "--json"], 0);
    assert_eq!(
        inspect["symbol"]["contract"],
        json!({"kind":"constant","type":"Int","value":"42"})
    );
    let refs = json_output(app, &["inspect", "limit", "--refs", "--json"], 0);
    assert_eq!(field(&refs["references"], "kind"), ["import", "constant"]);
    snapshot(&temp, app);
    let limits = module_path(app, "limits");
    fs::write(&limits, "pub const limit = 42\n").unwrap();
    assert_eq!(change(app, false)["changes"], json!([]));
    fs::write(&limits, "pub const limit = 43\n").unwrap();
    assert_eq!(
        field(&change(app, false)["changes"], "name"),
        ["demo.limits.limit"]
    );
}

#[test]
fn public_labels_survive_local_parameter_renaming() {
    let (temp, p) = program(&[("main", "pub fn read(from source: Int) -> Int => source\n")]);
    let app = p.directory();
    snapshot(&temp, app);
    let main = app.join("src/main.panda");
    fs::write(&main, "pub fn read(from input: Int) -> Int => input\n").unwrap();
    assert_eq!(change(app, false)["changes"], json!([]));
    fs::write(&main, "pub fn read(at input: Int) -> Int => input\n").unwrap();
    let diff = change(app, false);
    let change = &diff["changes"][0];
    assert_eq!(change["before"]["parameters"][0]["name"], "from");
    assert_eq!(change["after"]["parameters"][0]["name"], "at");
    assert_eq!(change["changedPaths"], json!(["/parameters/0/name"]));
}

#[test]
fn closure_implementation_is_private_and_its_calls_are_resolved() {
    let (_temp, p) = program(&[
        ("helpers", "pub fn id(n: Int) -> Int => n\n"),
        (
            "main",
            "use helpers.id\n\nfn main()\n  uses Console\n\n  let plus = fn(n: Int) => id(n)\n  do print(plus(5))\n",
        ),
    ]);
    let app = p.directory();
    let calls = json_output(app, &["inspect", "id", "--callers", "--json"], 0);
    assert_eq!(field(&calls["references"], "kind"), ["call"]);
    panda(app, &["run", "--locked"], 0);
    panda(app, &["verify", "--json"], 0);
}

#[test]
fn declaration_docs_share_one_source_and_keep_hidden_state_private() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let file = app.join("src/main.panda");
    let source = "# private note\n## A point 🐼\n##\n## Coordinates in pixels.\npub type Point\n    ## Horizontal position.\n    pub x: Int\n    ## Internal ID.\n    hidden: Int\n\nextend Point\n    ## Report x.\n    pub fn read() -> Int => @x  # implementation note\n\n## Detached.\n\npub fn answer() -> Int => 42\n\n## Also detached.\n# helper\npub const one = 1\n\npub type Status\n    ## Ready to draw.\n    Ready\n    Waiting\n\n## Not exported.\nfn helper() => ()\n";
    fs::write(&file, source.replace('\n', "\r\n")).unwrap();
    let docs = json_output(&app, &["doc", "--json"], 0);
    let symbol = |name| {
        docs["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .unwrap()
    };
    assert_eq!(
        symbol("demo.Point")["documentation"],
        "A point 🐼\n\nCoordinates in pixels."
    );
    assert_eq!(
        symbol("demo.Point")["memberDocumentation"],
        json!({"x":"Horizontal position."})
    );
    assert_eq!(
        symbol("demo.Status")["memberDocumentation"],
        json!({"Ready":"Ready to draw."})
    );
    assert_eq!(symbol("demo.Point.read")["documentation"], "Report x.");
    let inspect = json_output(&app, &["inspect", "Point", "--json"], 0);
    assert_eq!(
        inspect["symbol"]["documentation"],
        symbol("demo.Point")["documentation"]
    );
    assert_eq!(
        inspect["symbol"]["memberDocumentation"]["hidden"],
        "Internal ID."
    );
    let md = || String::from_utf8(panda(&app, &["doc"], 0).stdout).unwrap();
    let before = md();
    for hidden in [
        "private note",
        "implementation note",
        "Detached.",
        "Also detached.",
        "Not exported.",
        "Internal ID.",
        "hidden",
    ] {
        assert!(!docs.to_string().contains(hidden));
        assert!(!before.contains(hidden));
    }
    assert!(before.contains("Coordinates in pixels.") && before.contains("Report x."));
    panda(&app, &["fmt"], 0);
    assert_eq!(md(), before);
    let formatted = fs::read_to_string(&file).unwrap();
    assert!(formatted.contains("# private note") && formatted.contains("# implementation note"));
    panda(&app, &["fmt"], 0);
    assert_eq!(fs::read_to_string(&file).unwrap(), formatted);
    snapshot(&temp, &app);
    fs::write(&file, formatted.replace("in pixels", "in points")).unwrap();
    assert_eq!(change(&app, false)["changes"], json!([]));
}

#[test]
fn host_effect_paths_follow_closed_dispatch_and_bound_open_witnesses() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    let source = r#"pub interface Payment
  within Network, Clock

  fn charge() -> Int
    uses Payment

pub type Wallet
  amount: Int

fn send() -> Int
  uses Network

  3

extend Wallet as Payment
  fn charge() -> Int => @amount

pub fn checkout(p: Payment) -> Int
  uses Payment

  do p.charge()

pub fn generic[T: Payment](p: T) -> Int
  uses Payment

  do p.charge()

fn main()
  uses Payment, Console

  do print(do checkout(Wallet(amount: 1) as Payment))
"#;
    fs::write(&main, source).unwrap();
    let inspect = |id| json_output(&app, &["inspect", id, "--json"], 0);
    assert_eq!(
        inspect("Payment")["symbol"]["contract"]["within"],
        json!(["Clock", "Network"])
    );
    assert_eq!(
        inspect("main")["hostRequirements"]["effects"],
        json!(["Console"])
    );
    let conservative = inspect("generic");
    assert_eq!(
        conservative["hostRequirements"]["effects"],
        json!(["Clock", "Network"])
    );
    assert_eq!(
        conservative["hostRequirements"]["paths"][0]["source"],
        "ceiling"
    );
    snapshot(&temp, &app);
    let remote = source.replace(" => @amount", "\n    uses Network\n\n    do send()");
    fs::write(&main, &remote).unwrap();
    let now = inspect("main");
    assert_eq!(
        now["symbol"]["contract"]["effects"],
        json!(["Console", "demo.Payment"])
    );
    let host = &now["hostRequirements"];
    assert_eq!(host["effects"], json!(["Console", "Network"]));
    let network = host["paths"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["effect"] == "Network")
        .unwrap();
    assert_eq!(
        network["via"],
        json!([
            "demo.main",
            "demo.checkout",
            "demo.Payment.charge",
            "demo.Wallet as demo.Payment.charge",
            "demo.send"
        ])
    );
    assert_eq!(network["locations"].as_array().unwrap().len(), 5);
    let diff = change(&app, true);
    assert_eq!(
        diff["entryHostChange"]["addedHostEffects"],
        json!(["Network"])
    );
    let checkout = diff["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "demo.checkout")
        .unwrap();
    assert_eq!(checkout["addedEffects"], json!([]));
    assert_eq!(checkout["addedHostEffects"], json!(["Network"]));
    assert_eq!(
        checkout["afterHostRequirements"]["paths"][0]["source"],
        "declaration"
    );
    assert_eq!(checkout["before"], checkout["after"]);
    let aliased = remote
        .replace(
            "pub type Wallet",
            "pub alias Billing = Payment\n\npub type Wallet",
        )
        .replace("as Payment", "as Billing")
        .replace("uses Payment", "uses Billing")
        .replace("T: Payment", "T: Billing");
    fs::write(&main, &aliased).unwrap();
    let routed = inspect("main");
    assert_eq!(routed["checked"], true, "{routed}");
    assert_eq!(routed["symbol"]["contract"], now["symbol"]["contract"]);
    assert_eq!(routed["hostRequirements"]["effects"], host["effects"]);
    assert_eq!(
        inspect("generic")["hostRequirements"]["effects"],
        json!(["Clock", "Network"])
    );
    let callers = json_output(&app, &["inspect", "--refs", "send", "--json"], 0);
    assert_eq!(
        field(&callers["references"], "from"),
        ["demo.Wallet as demo.Payment.charge"]
    );
    fs::write(
        &main,
        aliased.replace("within Network, Clock", "within Clock"),
    )
    .unwrap();
    let blocked = inspect("main");
    assert_eq!(blocked["checked"], false);
    assert!(blocked.get("hostRequirements").is_none());
    fs::write(
        &main,
        remote.replace("within Network, Clock", "within Clock"),
    )
    .unwrap();
    let partial = inspect("main");
    assert_eq!(partial["checked"], false);
    assert!(partial.get("hostRequirements").is_none());
}

#[test]
fn diff_locates_evaluated_defaults_bounds_and_restrictions() {
    let source = r#"const factor = 3

pub type Options
  pub init
  pub size: Int = factor * 2
  hidden: Int = 7
  pub count: Int = 4

pub alias Pixel = Int[0..=255]

pub interface Label
  fn label() -> String

pub interface Title
  fn label() -> String

pub fn show[T: Label](item: T) -> String => item.label()

pub fn size(input: String) -> Int
  forbids HeapAlloc

  input.bytes().length()
"#;
    let main = "use data\n\nfn main()\n  discard data.Options()\n  let pixel: data.Pixel = 200\n  discard pixel\n";
    let (temp, p) = program(&[("main", main), ("data", source)]);
    let app = p.directory();
    let file = module_path(app, "data");
    snapshot(&temp, app);
    let equivalent = source
        .replace("factor * 2", "6")
        .replace("hidden: Int = 7", "secret: Int = 8");
    fs::write(&file, equivalent).unwrap();
    let unchanged = change(app, false);
    assert_eq!(unchanged["checked"], true, "{unchanged}");
    assert_eq!(unchanged["changes"], json!([]));
    let updated = source
        .replace("factor = 3", "factor = 4")
        .replace("0..=255", "0..=250")
        .replace("T: Label", "T: Title")
        .replace("  forbids HeapAlloc\n\n", "");
    fs::write(&file, &updated).unwrap();
    let diff = change(app, false);
    assert_eq!(diff["checked"], true, "{diff}");
    let changes = &diff["changes"];
    assert_eq!(
        field(changes, "name"),
        [
            "demo.data.Options",
            "demo.data.Pixel",
            "demo.data.show",
            "demo.data.size"
        ]
    );
    for (i, path) in ["/fields/0/default", "/base", "/bounds/T", "/forbids"]
        .iter()
        .enumerate()
    {
        let item = &changes[i];
        assert_eq!(item["changedPaths"], json!([path]), "{item}");
        assert_ne!(item["before"].pointer(path), item["after"].pointer(path));
    }
    assert_eq!(changes[0]["before"]["fields"][0]["default"], "6");
    assert_eq!(changes[0]["after"]["fields"][0]["default"], "8");
    assert_eq!(changes[0]["affected"], json!(["demo.main"]));
    assert!(!changes.to_string().contains("hidden"));
    assert_eq!(change(app, true)["changes"], json!([]));
    fs::write(
        &file,
        source.replace("pub size:", "pub max: Int = 8\n  pub size:"),
    )
    .unwrap();
    let added = change(app, false);
    assert_eq!(added["checked"], true, "{added}");
    assert_eq!(added["changes"][0]["changedPaths"], json!(["/fields"]));
    fs::write(&file, source.replace("0..=255", "0..=100")).unwrap();
    let partial = change(app, false);
    assert_eq!(partial["checked"], false);
    let pixel = &partial["changes"][0];
    assert_eq!(pixel["name"], "demo.data.Pixel");
    assert_eq!(pixel["changedPaths"], json!(["/base"]));
    assert_eq!(pixel["affected"], json!(["demo.main"]));
}

#[test]
fn diff_tracks_checked_validators_and_private_dependencies() {
    let source = r#"pub type Age = Int where valid?(@)

const minimum = 18

fn valid?(n: Int) => accept?(n)

fn accept?(n: Int)
  if n < 0
    false
  else
    n >= minimum

fn unrelated?() => false
"#;
    let main = r#"use identity

fn parse(raw: Int) -> identity.Age
  fails Invalid[identity.Age]

  try identity.Age(raw)

fn main()
  discard parse(18).ok?()
"#;
    let (temp, p) = program(&[("main", main), ("identity", source)]);
    let app = p.directory();
    let file = module_path(app, "identity");
    snapshot(&temp, app);
    let formatted = format!("# 🐼\n{source}")
        .replace(" => accept?(n)", "\n  accept?(\n    n,\n  )  # comment")
        .replace("n >= minimum", "n>=minimum")
        .replace("unrelated?() => false", "unrelated?() => true");
    fs::write(&file, &formatted).unwrap();
    let unchanged = change(app, false);
    assert_eq!(unchanged["checked"], true, "{unchanged}");
    assert_eq!(unchanged["changes"], json!([]));
    for (new, changed) in [
        (source.replace("18", "19"), "minimum"),
        (formatted.replace(">=", ">"), "accept?"),
        (
            source.replace("=> accept?(n)", "=> accept?(n) and n < 40"),
            "valid?",
        ),
    ] {
        fs::write(&file, &new).unwrap();
        let diff = change(app, false);
        assert_eq!(diff["checked"], true, "{diff}");
        assert_eq!(
            field(&diff["changes"], "name"),
            ["demo.identity.Age"],
            "{diff}"
        );
        let item = &diff["changes"][0];
        assert_eq!(item["kind"], "changed");
        assert_eq!(item["before"], item["after"]);
        assert!(item.get("changedPaths").is_none());
        assert_eq!(item["affected"], json!(["demo.main", "demo.parse"]));
        for side in ["beforeSites", "afterSites"] {
            assert_eq!(field(&item[side], "from"), ["demo.parse", "demo.main"]);
            assert_eq!(item[side][0]["depth"], 1);
            assert_eq!(item[side][1]["depth"], 2);
        }
        let evidence = &item["validatorChanges"];
        assert_eq!(
            field(evidence, "name"),
            [format!("demo.identity.{changed}")]
        );
        assert_eq!(evidence[0]["kind"], "changed");
        if changed == "minimum" {
            assert_eq!(
                evidence[0]["constantChange"],
                json!({"type":"Int","before":"18","after":"19"})
            );
            let text = String::from_utf8(panda(app, &["diff", "../old"], 0).stdout).unwrap();
            assert!(text.contains("validator changed demo.identity.minimum  18 -> 19"));
        } else {
            assert!(evidence[0].get("constantChange").is_none());
        }
        let at = |s: &str| {
            let prefix = if changed == "minimum" {
                "const "
            } else {
                "fn "
            };
            s.find(&format!("{prefix}{changed}")).unwrap() + prefix.len()
        };
        assert_eq!(evidence[0]["beforeLocation"]["startByte"], at(source));
        assert_eq!(evidence[0]["afterLocation"]["startByte"], at(&new));
        assert_eq!(change(app, true)["changes"], json!([]));
    }
    assert!(
        String::from_utf8(panda(app, &["diff", "../old"], 0).stdout)
            .unwrap()
            .contains("validator changed demo.identity.valid?")
    );
    fs::write(&file, source.replace("n >= minimum", "missing(n)")).unwrap();
    let partial = change(app, false);
    assert_eq!(partial["checked"], false);
    assert_eq!(partial["changes"], json!([]));
}

#[test]
fn diff_follows_private_constructor_defaults_and_ignores_literal_wrapping() {
    let source = r#"pub type Token = String where valid?(@)

type Rule
  prefix: String = "test"

fn valid?(text: String) => text.contains?(Rule().prefix) and text.contains?("a#b")
"#;
    let (temp, p) = program(&[("main", source)]);
    let app = p.directory();
    let main = app.join("src/main.panda");
    snapshot(&temp, app);
    let wrapped = source.replace("\"a#b\"", "\"a#\" \\\n    \"b\"");
    fs::write(&main, &wrapped).unwrap();
    let same = change(app, false);
    assert_eq!(same["checked"], true, "{same}");
    assert_eq!(same["changes"], json!([]));
    let updated = wrapped.replace("test", "live");
    fs::write(&main, &updated).unwrap();
    let diff = change(app, false);
    assert_eq!(diff["checked"], true, "{diff}");
    assert_eq!(field(&diff["changes"], "name"), ["demo.Token"]);
    let evidence = &diff["changes"][0]["validatorChanges"];
    assert_eq!(field(evidence, "name"), ["demo.Rule"]);
    assert!(!evidence.to_string().contains("live"));
}

#[test]
fn diff_tracks_the_specialized_validator_implementation_only() {
    let source = r#"pub type Age = Int where valid?(@)

fn valid?(n: Int) => accept?(Candidate(score: n))

interface Within
  fn enough?()

type Candidate
  score: Int

extend Candidate as Within
  fn enough?() => @score >= 18

type Other
  score: Int

extend Other as Within
  fn enough?() => true

fn accept?[T: Within](value: T) => value.enough?()
"#;
    let (temp, p) = program(&[("main", source)]);
    let app = p.directory();
    let main = app.join("src/main.panda");
    snapshot(&temp, app);
    fs::write(&main, source.replace("true", "false")).unwrap();
    let other = change(app, false);
    assert_eq!(other["checked"], true, "{other}");
    assert_eq!(other["changes"], json!([]));
    fs::write(&main, source.replace(">=", ">")).unwrap();
    let diff = change(app, false);
    assert_eq!(field(&diff["changes"], "name"), ["demo.Age"]);
    assert_eq!(
        field(&diff["changes"][0]["validatorChanges"], "name"),
        ["demo.Candidate as demo.Within.enough?"]
    );
}

#[test]
fn diff_follows_recursive_methods_and_wrapped_pipeline_stages() {
    let source = r#"pub type Level = Int where valid?(@)

fn valid?(n: Int) => n
  |> level?($, 10)

fn level?(n: Int, limit: Int)
  Rule(limit: limit).allows?(n)

type Rule
  limit: Int

extend Rule
  fn allows?(n: Int)
    if n < 0
      level?(0, @limit)
    else
      n < @limit
"#;
    let (temp, p) = program(&[("main", source)]);
    let app = p.directory();
    let main = app.join("src/main.panda");
    snapshot(&temp, app);
    for (new, expected) in [
        (source.replace("\n  |>", " |>"), None),
        (source.replace("10", "11"), Some("demo.valid?")),
        (
            source.replace("n < @limit", "n <= @limit"),
            Some("demo.Rule.allows?"),
        ),
    ] {
        fs::write(&main, new).unwrap();
        let diff = change(app, false);
        assert_eq!(diff["checked"], true, "{diff}");
        if let Some(expected) = expected {
            assert_eq!(field(&diff["changes"], "name"), ["demo.Level"]);
            assert_eq!(
                field(&diff["changes"][0]["validatorChanges"], "name"),
                [expected]
            );
        } else {
            assert_eq!(diff["changes"], json!([]));
        }
    }
}

#[test]
fn diff_tracks_resolved_validator_calls_when_imports_change() {
    let source = "use initial.allow?\n\npub type Age = Int where valid?(@)\n\nfn valid?(n: Int) => allow?(n)\n";
    let (temp, p) = program(&[
        ("main", source),
        ("initial", "pub fn allow?(n: Int) => n >= 18"),
        ("later", "pub fn allow?(n: Int) => n > 18"),
    ]);
    let app = p.directory();
    snapshot(&temp, app);
    fs::write(
        app.join("src/main.panda"),
        source.replace("initial", "later"),
    )
    .unwrap();
    let diff = change(app, false);
    assert_eq!(diff["checked"], true, "{diff}");
    assert_eq!(field(&diff["changes"], "name"), ["demo.Age"]);
    let changes = &diff["changes"][0]["validatorChanges"];
    assert_eq!(
        field(changes, "name"),
        ["demo.initial.allow?", "demo.later.allow?", "demo.valid?"]
    );
    assert_eq!(field(changes, "kind"), ["removed", "added", "changed"]);
    assert!(changes[0].get("afterLocation").is_none());
    assert!(changes[1].get("beforeLocation").is_none());
}

#[test]
fn file_read_bytes_changes_the_host_route_without_adding_authority() {
    let source = r#"use std.fs

pub fn length() -> Int
  fails fs.FileError
  uses FileSystem.Read

  let data = try do fs.read("input")
  data.bytes().length()
"#;
    let (temp, project) = program(&[("main", source)]);
    let app = project.directory();
    snapshot(&temp, app);
    let bytes = source
        .replace("fs.read(", "fs.read_bytes(")
        .replace("data.bytes()", "data");
    fs::write(app.join("src/main.panda"), bytes).unwrap();
    let report = json_output(app, &["inspect", "length", "--memory", "--json"], 0);
    assert_eq!(report["checked"], true);
    assert_eq!(
        report["bodyRequirements"]["calls"][0]["name"],
        "std.fs.read_bytes"
    );
    assert_eq!(
        report["hostRequirements"]["effects"],
        json!(["FileSystem.Read"])
    );
    assert_eq!(report["memory"]["counts"]["allocate"], 1);
    let diff = change(app, true);
    let call = &diff["changes"][0];
    assert_eq!(call["name"], "demo.length");
    assert_eq!(call["addedHostEffects"], json!([]));
    assert_eq!(call["removedHostEffects"], json!([]));
    assert_eq!(
        call["beforeHostRequirements"]["paths"][0]["via"],
        json!(["demo.length", "std.fs.read"])
    );
    assert_eq!(call["afterHostRequirements"], report["hostRequirements"]);
}

#[test]
fn diff_tracks_entry_presence_and_primitive_host_routes() {
    let source = "pub fn report()\n  uses Console\n\n  do print(42)\n";
    let (temp, p) = program(&[("main", source)]);
    let app = p.directory();
    let main = app.join("src/main.panda");
    snapshot(&temp, app);
    fs::write(&main, format!("{source}\nfn main() => ()\n")).unwrap();
    let pure = change(app, false);
    assert_eq!(pure["changes"], json!([]));
    assert_eq!(pure["entryHostChange"]["kind"], "added");
    assert!(change(app, true).get("entryHostChange").is_none());
    fs::write(
        &main,
        format!("{source}\nfn main()\n  uses Console\n\n  do report()"),
    )
    .unwrap();
    let changed = change(app, true);
    let entry = &changed["entryHostChange"];
    assert_eq!(entry["kind"], "added");
    assert_eq!(entry["addedHostEffects"], json!(["Console"]));
    assert_eq!(
        entry["beforeHostRequirements"],
        json!({"paths":[], "effects":[]})
    );
    assert_eq!(
        entry["afterHostRequirements"]["paths"][0]["via"],
        json!(["demo.main", "demo.report", "print"])
    );
    let reverse = json_output(
        app,
        &["diff", ".", "--project", "../old", "--effects", "--json"],
        0,
    );
    let removed = &reverse["entryHostChange"];
    assert_eq!(removed["kind"], "removed");
    assert_eq!(removed["removedHostEffects"], json!(["Console"]));
    assert_eq!(
        removed["beforeHostRequirements"],
        entry["afterHostRequirements"]
    );

    let routed = "fn output()\n  uses Console\n\n  do print(42)\n\npub fn report()\n  uses Console\n\n  do output()";
    fs::write(&main, routed).unwrap();
    let diff = change(app, true);
    assert!(diff.get("entryHostChange").is_none());
    assert_eq!(field(&diff["changes"], "name"), ["demo.report"]);
    let entry = &diff["changes"][0];
    assert_eq!(entry["addedEffects"], json!([]));
    assert_eq!(entry["addedHostEffects"], json!([]));
    assert_eq!(
        entry["beforeLocation"]["startByte"],
        source.find("report").unwrap()
    );
    assert_eq!(
        entry["afterLocation"]["startByte"],
        routed.find("report").unwrap()
    );
    assert_eq!(
        entry["afterHostRequirements"]["paths"][0]["via"],
        json!(["demo.report", "demo.output", "print"])
    );

    fs::write(&main, format!("{routed}\nfn main() => broken()")).unwrap();
    let partial = change(app, true);
    assert_eq!(partial["checked"], false);
    assert!(partial.get("entryHostChange").is_none());
    assert_eq!(partial["changes"], json!([]));
    assert!(
        String::from_utf8(panda(app, &["diff", "../old"], 0).stdout)
            .unwrap()
            .contains("found in partial analysis")
    );
}

#[test]
fn public_json_contracts_include_resolved_wire_fields_without_synthetic_helpers() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    let code = r#"use std.json

pub type Endpoint
  pub init
  pub port: Int = 8080

extend type Endpoint as json.Decodable
  derive

extend Endpoint as json.Encodable
  derive

fn main() => ()
"#;
    fs::write(&main, code).unwrap();
    json_output(&app, &["verify", "--json"], 0);
    let key = "demo.Endpoint as std.json.Decodable";
    let info = json_output(&app, &["inspect", key, "--json"], 0);
    let contract = &info["symbol"]["contract"];
    assert_eq!(contract["derived"], true);
    assert_eq!(contract["wireFields"][0]["name"], "port");
    assert_eq!(contract["wireFields"][0]["type"], "Int");
    assert_eq!(contract["wireFields"][0]["default"], "8080");
    let docs = json_output(&app, &["doc", "--json"], 0);
    for symbol in docs["symbols"].as_array().unwrap() {
        assert!(!symbol["name"].as_str().unwrap().starts_with("std."));
    }
    snapshot(&temp, &app);
    fs::write(&main, code.replace("8080", "8081")).unwrap();
    let diff = change(&app, false);
    let wire = diff["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == key)
        .unwrap();
    assert_eq!(wire["changedPaths"], json!(["/wireFields/0/default"]));
    assert_eq!(change(&app, true)["changes"], json!([]));
    let hidden = code.replace("pub port", "port");
    fs::write(&main, &hidden).unwrap();
    let invalid = json_output(&app, &["check", "--json"], 1);
    let d = &invalid["diagnostics"][0];
    assert_eq!(d["code"], "E0203");
    assert_eq!(d["primary"]["startByte"], hidden.find("derive").unwrap());
    assert_eq!(
        d["related"][0]["location"]["startByte"],
        hidden.find("port:").unwrap()
    );
    panda(&app, &["fix"], 1);
    assert_eq!(fs::read_to_string(&main).unwrap(), hidden);
    for import in ["use std.json", "use std.json\n  encode"] {
        fs::write(&main, format!("{import}\n\nfn main() => ()\n")).unwrap();
        panda(&app, &["fix"], 0);
        assert_eq!(fs::read_to_string(&main).unwrap().trim(), "fn main() => ()");
    }
}

#[test]
fn variant_references_use_the_owner_in_scripts_and_modules() {
    let temp = Temp::new();
    let source = include_str!("../../examples/0.2/readings.panda");
    fs::write(temp.0.join("readings.panda"), source).unwrap();
    let lint = json_output(&temp.0, &["lint", "readings.panda", "--json"], 0);
    assert_eq!(lint["ok"], true);
    let app = temp.package("readings", false);
    fs::write(app.join("src/main.panda"), source).unwrap();
    let view = json_output(&app, &["inspect", "ReadingError", "--refs", "--json"], 0);
    let users: Vec<_> = view["references"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "variant")
        .map(|r| r["from"].as_str().unwrap())
        .collect();
    assert_eq!(users, ["readings.calibrate", "readings.report"]);
}

#[test]
fn unhandled_result_paths_identify_the_binding_and_the_branch_without_a_repair() {
    let source = "fn check_path(ready: Bool)
  # 🐼
  let stored = 1 + 2
  if ready
    match stored
      Ok(_) -> ()
      Err(_) -> ()";
    let (_temp, p) = program(&[("main", source)]);
    let app = p.directory();
    let issue = &json_output(app, &["check", "--json"], 1)["diagnostics"][0];
    assert_eq!(issue["code"], "E0601");
    let primary = &issue["primary"];
    assert_eq!(primary["startByte"], source.find("stored").unwrap());
    assert_eq!(
        primary["endByte"],
        source.find("stored").unwrap() + "stored".len()
    );
    let branch = &issue["related"][0]["location"];
    assert_eq!(branch["file"], primary["file"]);
    assert_eq!(branch["startByte"], source.find("if ready").unwrap());
    assert_eq!(issue["failureTypes"], json!(["Overflow"]));
    assert_eq!(
        issue["reviewOptions"],
        json!(["match", "try", "passResult"])
    );
    assert!(issue.get("suggestions").is_none());
    panda(app, &["fix"], 1);
    assert_eq!(
        fs::read_to_string(app.join("src/main.panda")).unwrap(),
        source
    );
}

#[test]
fn math_calls_keep_contracts_across_module_boundaries() {
    let (_temp, project) = program(&[
        (
            "stats",
            r#"use std.math
  lcm
  minimum
  pow
  sum

pub fn interval(a: Int, b: Int) -> Int
  fails Overflow
  forbids HeapAlloc

  try lcm(a, b)

pub fn power(base: Int, exponent: Int) -> Int
  fails DivisionByZero, InexactDivision, Overflow
  forbids HeapAlloc

  try pow(base, exponent)

pub fn total(items: Array[Int]) -> Int
  fails Overflow
  forbids HeapAlloc

  try sum(items)

pub fn least(items: Array[Int]) -> Option[Int]
  forbids HeapAlloc

  minimum(items)
"#,
        ),
        (
            "main",
            r#"use stats
use std.math

fn main()
  fails Bounds, DivisionByZero, InexactDivision, Overflow
  uses Console

  let items = [3, -2, 5]
  do print(try stats.total(items))
  do print(try math.product(items))
  do print(try stats.least(items).require(Bounds))
  do print(try math.maximum(items).require(Bounds))
  do print(try stats.interval(-8, 12))
  do print(try stats.power(-2, 63))
"#,
        ),
    ]);
    let root = project.directory();
    for (name, input, output, fails) in [
        ("stats.total", "Array[Int]", "Int", json!(["Overflow"])),
        ("stats.least", "Array[Int]", "Option[Int]", json!([])),
        ("stats.interval", "Int", "Int", json!(["Overflow"])),
        (
            "stats.power",
            "Int",
            "Int",
            json!(["DivisionByZero", "InexactDivision", "Overflow"]),
        ),
    ] {
        let view = json_output(root, &["inspect", name, "--memory", "--json"], 0);
        let contract = &view["symbol"]["contract"];
        assert_eq!(contract["parameters"][0]["type"], input);
        assert_eq!(contract["returns"], output);
        assert_eq!(contract["fails"], fails);
        assert_eq!(contract["forbids"], json!(["HeapAlloc"]));
        assert_eq!(view["bodyRequirements"]["effects"], json!([]));
        assert_eq!(view["hostRequirements"]["effects"], json!([]));
        assert!(view["memory"]["counts"].get("possibleCopy").is_none());
    }
    assert_eq!(
        panda(root, &["run", "--locked"], 0).stdout,
        b"6\n-30\n-2\n5\n24\n-9223372036854775808\n"
    );
}

#[test]
fn shortening_exclusive_rows_requires_no_heap_and_reports_only_exclusive_writes() {
    let source = r#"fn trim(mut rows: Array[Buffer[Int]], size: Int)
  fails Bounds
  forbids HeapAlloc

  try rows.truncate!(size)
  discard rows.pop!()
  rows.clear!()

fn main()
  fails Bounds

  mut rows: Array[Buffer[Int]] = []
  rows.push!(take Buffer(3, 2))
  try trim(mut rows, 1)
"#;
    let (_temp, p) = program(&[("main", source)]);
    let app = p.directory();
    let report = json_output(app, &["inspect", "trim", "--memory", "--json"], 0);
    let counts = &report["memory"]["counts"];
    assert_eq!(counts["exclusiveWrite"], 3, "{report}");
    assert!(counts.get("possibleAllocation").is_none());
    assert!(counts.get("possibleCopy").is_none());
    let profile = panda(app, &["run", "--profile", "memory"], 0);
    let measured: Value = serde_json::from_slice(&profile.stderr).unwrap();
    for operation in ["pop!", "clear!", "truncate!"] {
        let site = measured["sites"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["operation"] == operation)
            .unwrap();
        assert_eq!(site["allocations"], 0, "{measured}");
        assert_eq!(site["copiedBytes"], 0, "{measured}");
    }
    assert_eq!(measured["memory"]["liveBlocks"], 0);
}

#[test]
fn diffs_track_parameter_defaults_and_required_labels_as_public_contracts() {
    let api = "const step = 21\npub fn wait(*, delay timeout: Int = step * 2) -> Int => timeout\n";
    let (temp, project) = program(&[
        ("timer", api),
        ("main", "use timer.wait\nfn main()\n  discard wait()\n"),
    ]);
    let app = project.directory();
    let refs = json_output(app, &["inspect", "timer.step", "--refs", "--json"], 0);
    assert_eq!(field(&refs["references"], "from"), ["demo.timer.wait"]);
    snapshot(&temp, app);
    let file = module_path(app, "timer");
    fs::write(
        &file,
        api.replace("step * 2", "42").replace("timeout", "ms"),
    )
    .unwrap();
    assert_eq!(change(app, false)["changes"], json!([]));
    for (updated, path) in [
        (api.replace("21", "22"), "/parameters/0/default"),
        (api.replace("*, ", ""), "/parameters/0/labelRequired"),
        (api.replace(" = step * 2", ""), "/parameters/0/default"),
    ] {
        fs::write(&file, updated).unwrap();
        let diff = change(app, false);
        let item = &diff["changes"][0];
        assert_eq!(item["changedPaths"], json!([path]), "{diff}");
        assert_eq!(item["name"], "demo.timer.wait");
        assert_eq!(item["affected"], json!(["demo.main"]));
        assert_eq!(item["before"]["parameters"][0]["default"], "42");
    }
}

#[test]
fn folded_defaults_follow_numeric_aliases_before_contract_comparison() {
    let source = r#"pub alias Ratio = Fraction
pub alias Fraction = Float
pub alias Rate = Decimal

pub fn read(factor: Ratio = 2, rate: Rate = 4) -> Ratio => factor
"#;
    let (temp, p) = program(&[("main", source)]);
    let app = p.directory();
    let report = json_output(app, &["inspect", "read", "--json"], 0);
    let parameters = &report["symbol"]["contract"]["parameters"];
    assert_eq!(parameters[0]["default"], "2.0");
    assert_eq!(parameters[1]["default"], "4d");
    snapshot(&temp, app);
    fs::write(
        app.join("src/main.panda"),
        source.replace("= 2,", "= 2.0,").replace("= 4)", "= 4d)"),
    )
    .unwrap();
    assert_eq!(change(app, false)["changes"], json!([]));
}
